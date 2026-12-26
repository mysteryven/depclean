//! Finds uses of packages that no import shows: names in configuration files,
//! scripts, CI, styles and strings.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::Path,
    sync::Arc,
};

use aho_corasick::AhoCorasick;
use rayon::iter::{IntoParallelIterator, IntoParallelRefIterator, ParallelIterator};
use regex::bytes::Regex;
use serde_json::Value;

use super::{
    config::{Workspace, EXTENSIONS},
    packages::{typed_by, Packages},
    path::{dirname, extension, join},
};
use crate::{
    check::{build_ignorer, Checker, Reads},
    lockfile,
    mentions::{languages_of, Kind},
    options::Options,
    package::{self, keys, read_json},
};

/// The directories with a `package.json`.
pub struct Dirs<'w> {
    /// Those of packages that aren't workspaces, such as examples.
    nested: HashMap<String, Value>,
    workspaces: HashMap<&'w str, &'w Value>,
}

impl<'w> Dirs<'w> {
    pub fn new(root: &str, files: &[String], workspaces: &'w [Workspace]) -> Self {
        let workspaces: HashMap<&str, &Value> = workspaces
            .iter()
            .map(|workspace| (workspace.dir.as_str(), &workspace.manifest))
            .collect();
        let manifests = files.iter().filter(|file| file.ends_with("/package.json"));
        let nested = manifests.filter_map(|file| {
            let file = join(root, file);
            let dir = dirname(&file);
            let is_nested = !workspaces.contains_key(dir);
            let manifest = is_nested.then(|| read_json(Path::new(&file)).ok())??;
            Some((dir.to_string(), manifest))
        });
        Self {
            nested: nested.collect(),
            workspaces,
        }
    }

    /// The package a file is in, unless that is a workspace.
    pub fn nested(&self, file: &str) -> Option<&Value> {
        self.nested.get(self.find(file)?)
    }

    fn find<'f>(&self, file: &'f str) -> Option<&'f str> {
        let mut dir = dirname(file);
        loop {
            if self.workspaces.contains_key(dir) || self.nested.contains_key(dir) {
                return Some(dir);
            }
            let above = dirname(dir);
            if above.len() >= dir.len() {
                return None;
            }
            dir = above;
        }
    }

    fn manifest(&self, dir: &str) -> Option<&Value> {
        let workspace = self.workspaces.get(dir).copied();
        workspace.or_else(|| self.nested.get(dir))
    }
}

/// Whether the package says itself that it needs the other one.
pub fn declares(manifest: &Value, name: &str) -> bool {
    let kinds = ["dependencies", "devDependencies"];
    let mut listed = kinds.iter().filter_map(|kind| manifest.get(kind));
    listed.any(|listed| listed.get(name).is_some())
}

/// Which files count. Those with modules have the ones that are in use.
pub enum Scope<'s> {
    All,
    /// Configuration, and modules in use.
    Used(&'s HashSet<&'s str>),
    /// Modules in use, and what doesn't have to be one to be in use.
    Production(&'s HashSet<&'s str>),
}

impl Scope<'_> {
    fn has(&self, file: &str, dir: &Path) -> bool {
        let kind = Kind::of(Path::new(file), dir);
        match self {
            Self::All => true,
            Self::Used(used) => {
                used.contains(file) || kind.is_some() || !EXTENSIONS.contains(&extension(file))
            }
            Self::Production(used) => {
                used.contains(file) || matches!(kind, Some(Kind::Style | Kind::Markup))
            }
        }
    }
}

/// Finds the packages of the project that a text names. Reading a file for its
/// imports is the time for that, as opening files takes the most time.
pub struct Names {
    names: Vec<String>,
    finder: AhoCorasick,
}

impl Names {
    pub fn new(workspaces: &[Workspace]) -> Result<Self, String> {
        let kinds = [
            "dependencies",
            "devDependencies",
            "peerDependencies",
            "optionalDependencies",
        ];
        let manifests = workspaces.iter().map(|workspace| &workspace.manifest);
        let names = manifests.flat_map(|manifest| kinds.map(|kind| keys(manifest, kind)));
        let names: BTreeSet<String> = names.flatten().flat_map(|name| to_texts(&name)).collect();
        let names: Vec<String> = names.into_iter().collect();
        let finder = AhoCorasick::new(&names).map_err(|error| error.to_string())?;
        Ok(Self { names, finder })
    }

    /// Gives the indices of the names.
    pub fn find(&self, source: &[u8]) -> Vec<usize> {
        let found = self.finder.find_overlapping_iter(source);
        let mut found: Vec<usize> = found.map(|found| found.pattern().as_usize()).collect();
        found.sort_unstable();
        found.dedup();
        found
    }
}

/// What to look for: `@types/a` is there for `a`, and `~icons/a/…` comes from
/// `@iconify-json/a`. Compilers are there for their languages.
fn to_texts(name: &str) -> Vec<String> {
    if let Some(icons) = name.strip_prefix("@iconify-json") {
        return vec![icons.to_string()];
    }
    let mut texts = vec![typed_by(name).unwrap_or_else(|| name.to_string())];
    texts.extend(languages_of(name).map(String::from));
    texts
}

/// What is known about files that were read before.
pub struct Seen<'f> {
    pub names: &'f Names,
    /// Their imports count already.
    pub done: HashSet<&'f str>,
    /// The packages that they name.
    pub named: HashMap<&'f str, Vec<usize>>,
}

/// Looks for the packages that nothing is known to use yet.
pub fn find(
    root: &str,
    files: &[String],
    dirs: &Dirs,
    scope: &Scope,
    seen: &Seen,
    options: &Options,
    packages: &mut Packages,
) -> Result<(), String> {
    if !packages.is_any_installed() {
        let mut locked = lockfile::read(Path::new(root));
        // Lockfiles only have the packages of others.
        locked.extend(dirs.workspaces.values().filter_map(|manifest| {
            let name = manifest.get("name")?.as_str()?;
            Some((name.to_string(), Arc::new(Value::clone(manifest))))
        }));
        packages.locked = Arc::new(locked);
    }
    packages.credit_implied();
    let unused = packages.unused();
    if unused.is_empty() {
        return Ok(());
    }
    // Most code doesn't name any of them, so it doesn't have to be parsed.
    let texts: BTreeSet<String> = unused.iter().flat_map(|name| to_texts(name)).collect();
    let text: Vec<String> = texts.iter().map(|text| regex::escape(text)).collect();
    let text = Regex::new(&text.join("|")).map_err(|error| error.to_string())?;
    let is_wanted = |index: &usize| texts.contains(&seen.names.names[*index]);
    let skipped = seen.named.iter();
    let skipped = skipped.filter(|(_, named)| !named.iter().any(is_wanted));
    let reads = Reads {
        text,
        done: &seen.done,
        skipped: skipped.map(|(file, _)| *file).collect(),
    };

    let ignorer = build_ignorer(Path::new(root), options)?;
    let mut by_dir: HashMap<String, Vec<String>> = HashMap::new();
    for file in files {
        let file = join(root, file);
        let is_ignored = ignorer.matched_path_or_any_parents(&file, false);
        if is_ignored.is_ignore() {
            continue;
        }
        if let Some(dir) = dirs.find(&file).map(String::from) {
            by_dir.entry(dir).or_default().push(file);
        }
    }
    let installed = package::Packages::new(packages.locked.clone());
    let found = by_dir.into_par_iter().map(|(dir, files)| {
        let Some((owner, manifest)) = packages.owner(&dir).zip(dirs.manifest(&dir)) else {
            return Ok(None);
        };
        let mut deps = packages.listed_around(owner);
        if dirs.nested.contains_key(&dir) {
            let own = [
                keys(manifest, "dependencies"),
                keys(manifest, "devDependencies"),
            ]
            .concat();
            deps.retain(|name| !own.contains(name));
        }
        if !deps.iter().any(|name| unused.contains(name)) {
            return Ok(None);
        }
        let dir = Path::new(&dir);
        let mut checker = Checker::new(dir, manifest, &deps, &installed, options)?;
        checker.reads = Some(&reads);
        let files = files.par_iter().filter(|file| scope.has(file, dir));
        let names = files.flat_map_iter(|file| checker.check_file(Path::new(file), dir).0);
        let names: HashSet<String> = names.filter(|name| unused.contains(name)).collect();
        Ok(Some((owner, names)))
    });
    let found: Vec<_> = found.collect::<Result<_, String>>()?;
    for (owner, names) in found.into_iter().flatten() {
        packages.credit_names(owner, names);
    }
    packages.credit_implied();
    Ok(())
}
