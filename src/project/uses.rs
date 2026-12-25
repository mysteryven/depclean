//! Finds uses of packages that no import shows: names in configuration files,
//! scripts, CI, styles and strings.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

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
    mentions::Kind,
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

/// Looks for the packages that nothing is known to use yet. The imports of the
/// files in `done` count already.
pub fn find(
    root: &str,
    files: &[String],
    dirs: &Dirs,
    scope: &Scope,
    done: &HashSet<&str>,
    options: &Options,
    packages: &mut Packages,
) -> Result<(), String> {
    packages.credit_implied();
    let unused = packages.unused();
    if unused.is_empty() {
        return Ok(());
    }
    // Most code doesn't name any of them, so it doesn't have to be parsed.
    let names = unused.iter().map(|name| {
        let typed = typed_by(name);
        regex::escape(typed.as_deref().unwrap_or(name))
    });
    let text = names.collect::<Vec<_>>().join("|");
    let text = Regex::new(&text).map_err(|error| error.to_string())?;
    let reads = Reads { text, done };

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
    let installed = package::Packages::default();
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
