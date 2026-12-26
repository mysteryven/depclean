//! Finds unused and unlisted dependencies.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use rayon::iter::{IntoParallelRefIterator, ParallelIterator};
use serde_json::Value;

use super::{
    compilers::Compilers,
    config::{Mode, Workspace},
    issues::Issue,
    lines::Position,
    manifest::locate,
    path::{extension, join, relative},
    resolve::package_of,
};
use crate::{
    lockfile::Locked,
    mentions::companions_of,
    package::{keys, read_json},
};

/// What an installed package says about itself.
struct Installed {
    binaries: Vec<String>,
    peers: Vec<String>,
    optional: Vec<String>,
    has_types: bool,
}

/// The configuration of React Router says whether the program needs these.
fn knows_companions(name: &str, dir: &str) -> bool {
    let extensions = ["js", "jsx", "ts", "tsx", "mjs", "mts"];
    let mut files = extensions.iter();
    name == "@react-router/dev"
        && files.any(|end| Path::new(&join(dir, &format!("react-router.config.{end}"))).is_file())
}

type Cache = Mutex<HashMap<PathBuf, Option<Arc<Installed>>>>;

fn find_installed(name: &str, dir: &str, cache: &Cache) -> Option<Arc<Installed>> {
    Path::new(dir).ancestors().find_map(|dir| {
        let file = dir.join("node_modules").join(name).join("package.json");
        if let Some(found) = cache.lock().unwrap().get(&file) {
            return found.clone();
        }
        let manifest = file.is_file().then(|| read_json(&file).ok()).flatten();
        let found = manifest.map(|manifest| {
            let has = |key: &str| manifest.get(key).is_some_and(Value::is_string);
            Arc::new(Installed {
                binaries: match has("bin") {
                    true => vec![without_scope(name).to_string()],
                    false => {
                        let names = keys(&manifest, "bin");
                        names
                            .iter()
                            .map(|name| without_scope(name).to_string())
                            .collect()
                    }
                },
                peers: keys(&manifest, "peerDependencies"),
                optional: keys(&manifest, "optionalDependencies"),
                has_types: has("types") || has("typings"),
            })
        });
        cache.lock().unwrap().insert(file, found.clone());
        found
    })
}

pub fn without_scope(name: &str) -> &str {
    let rest = name.strip_prefix('@').and_then(|name| name.split_once('/'));
    rest.map_or(name, |(_, name)| name)
}

/// The DefinitelyTyped package for a package, unless it is one itself.
pub fn types_for(name: &str) -> Option<String> {
    let scoped = name.strip_prefix('@');
    match scoped.and_then(|name| name.split_once('/')) {
        Some(("types", _)) => None,
        Some((scope, name)) => Some(format!("@types/{scope}__{name}")),
        None => Some(format!("@types/{name}")),
    }
}

/// The package that `@types/name` is for.
pub fn typed_by(name: &str) -> Option<String> {
    let name = name.strip_prefix("@types/")?;
    Some(match name.split_once("__") {
        Some((scope, name)) => format!("@{scope}/{name}"),
        None => name.to_string(),
    })
}

/// What a workspace lists, and which of it is in use.
struct Listed<'w> {
    workspace: &'w Workspace,
    name: String,
    /// This workspace and those around it, the closest first.
    around: Vec<usize>,
    dependencies: Vec<String>,
    /// What it needs to run.
    production: Vec<String>,
    dev: Vec<String>,
    optional_peers: Vec<String>,
    all: HashSet<String>,
    /// Packages, and which others have them as a peer dependency.
    hosts: HashMap<String, Vec<String>>,
    binaries: HashMap<String, BTreeSet<String>>,
    with_types: HashSet<String>,
    not_installed: Vec<String>,
    used: HashSet<String>,
}

/// A use of a package.
#[derive(Clone, Copy)]
pub struct Reference<'r> {
    pub name: &'r str,
    /// Types and tools can come from any kind of dependency.
    pub is_type_only: bool,
    pub is_installed: bool,
    /// The package publishes types that need it, so it can't be for development.
    pub is_published: bool,
    /// This use doesn't count for production.
    pub is_development: bool,
    /// The code handles that it is missing.
    pub is_caught: bool,
}

pub struct Packages<'w> {
    mode: Mode,
    /// Workspaces by directory, the deepest first.
    dirs: Vec<(&'w str, usize)>,
    cache: Cache,
    listed: Vec<Listed<'w>>,
    names: HashSet<String>,
    /// What the lockfile says about packages that aren't installed.
    pub locked: Arc<Locked>,
}

impl<'w> Packages<'w> {
    pub fn new(workspaces: &'w [Workspace], mode: Mode) -> Self {
        let cache = Cache::default();
        let listed = workspaces.par_iter().map(|workspace| {
            let is_around = |index: &usize| {
                let other = &workspaces[*index];
                other.is_included && relative(&other.dir, &workspace.dir).is_some()
            };
            let mut around: Vec<usize> = (0..workspaces.len()).filter(is_around).collect();
            around.sort_by_key(|index| std::cmp::Reverse(workspaces[*index].dir.len()));
            if mode.is_strict() {
                around.truncate(1);
            }
            Listed::new(workspace, around, &cache, mode)
        });
        let dirs = workspaces.iter().enumerate();
        let mut dirs: Vec<(&str, usize)> = dirs
            .map(|(index, workspace)| (workspace.dir.as_str(), index))
            .collect();
        dirs.sort_by_key(|(dir, _)| std::cmp::Reverse(dir.len()));
        let listed = listed.collect();
        Self {
            mode,
            dirs,
            cache,
            listed,
            names: workspaces.iter().map(Workspace::package_name).collect(),
            locked: Arc::default(),
        }
    }

    /// The workspace that a file or directory is in, unless it isn't included.
    pub fn owner(&self, path: &str) -> Option<usize> {
        let mut dirs = self.dirs.iter();
        let is_around = |dir: &str| dir == path || relative(dir, path).is_some();
        let found = dirs.find(|(dir, _)| is_around(dir));
        let found = found.map(|(_, index)| *index);
        found.filter(|index| self.listed[*index].workspace.is_included)
    }

    pub fn is_workspace(&self, name: &str) -> bool {
        let mut listed = self.listed.iter();
        listed.any(|listed| listed.workspace.is_included && listed.name == name)
    }

    pub fn is_installed(&self, name: &str, dir: &str) -> bool {
        find_installed(name, dir, &self.cache).is_some()
    }

    /// Records a use of a program. Returns whether a package has it.
    pub fn credit_binary(&mut self, workspace: usize, name: &str, is_development: bool) -> bool {
        let counts = !is_development || !self.mode.is_production();
        let around = self.listed[workspace].around.clone();
        for index in &around {
            let listed = &mut self.listed[*index];
            if let Some(packages) = listed.binaries.get(name) {
                if counts {
                    listed.used.extend(packages.iter().cloned());
                }
                return true;
            }
        }
        let mut is_known = false;
        for index in around {
            let listed = &mut self.listed[index];
            // It can be missing on this system.
            let packages = listed.not_installed.iter();
            let packages = packages.filter(|package| without_scope(package) == name);
            let packages: Vec<String> = packages.cloned().collect();
            is_known |= !packages.is_empty();
            if counts {
                listed.used.extend(packages);
            }
        }
        is_known
    }

    /// Compilers are there for their files, so nothing has to import them.
    pub fn credit_compilers(&mut self, workspace: usize, compilers: &Compilers, files: &[String]) {
        let compiles = |extensions: &[&str]| {
            let mut files = files.iter();
            files.any(|file| extensions.contains(&extension(file)))
        };
        let packages = compilers.packages.iter();
        let packages = packages.filter(|(_, extensions)| compiles(extensions));
        let names = packages.map(|(name, _)| name.to_string());
        self.listed[workspace].used.extend(names);
    }

    /// Whether imports of the package can lead to files of the project.
    pub fn is_known(&self, workspace: usize, name: &str) -> bool {
        let listed = &self.listed[workspace];
        let names = &mut listed.dependencies.iter().chain(&listed.dev);
        self.names.contains(name) || names.any(|other| other == name)
    }

    /// Records a use. Returns whether the package is listed where it should be.
    pub fn credit(&mut self, workspace: usize, reference: Reference) -> bool {
        let Reference { name, .. } = reference;
        let mode = self.mode;
        let counts = !reference.is_development || !mode.is_production();
        let credit = |listed: &mut Listed, name: &str| {
            if counts {
                listed.used.insert(name.to_string());
            }
        };
        let own = &self.listed[workspace];
        if matches!(name, "node" | "bun" | "deno") || own.name == name {
            return true;
        }
        let around = own.around.clone();
        let find = |name: &str, is_caught| {
            let mut around = around.iter().copied();
            around.find(|index| {
                let listed = &self.listed[*index];
                match mode.is_strict() && (!reference.is_type_only || reference.is_published) {
                    true => {
                        listed.production.iter().any(|other| other == name)
                            || is_caught && listed.optional_peers.iter().any(|other| other == name)
                    }
                    false => listed.all.contains(name),
                }
            })
        };
        let listing = find(name, reference.is_caught);
        let types = types_for(name);
        let types = types.and_then(|types| Some((find(&types, false)?, types)));
        let has_types = types.is_some();
        if let Some((index, types)) = types {
            if !self.listed[index].with_types.contains(name) {
                credit(&mut self.listed[index], &types);
            }
        }
        if let Some(index) = listing {
            credit(&mut self.listed[index], name);
            return true;
        }
        let own = &mut self.listed[workspace];
        let manifest = &own.workspace.manifest;
        let is_engine = manifest
            .get("engines")
            .is_some_and(|engines| engines.get(name).is_some());
        if has_types && reference.is_type_only || is_engine {
            return true;
        }
        let is_private = manifest.get("private").and_then(Value::as_bool) == Some(true);
        if is_private && self.names.contains(name) && !mode.is_strict() {
            credit(own, name);
            return true;
        }
        if reference.is_installed && !mode.is_strict() {
            for index in around {
                let listed = &mut self.listed[index];
                let hosts = listed.hosts.get(name).into_iter().flatten();
                if hosts.into_iter().any(|host| listed.all.contains(host)) {
                    credit(listed, name);
                    return true;
                }
            }
        }
        credit(&mut self.listed[workspace], name);
        false
    }

    /// Records the packages in `names` that the workspace has as dependencies.
    pub fn credit_dependencies(&mut self, workspace: usize, names: &HashSet<String>) {
        let listed = &mut self.listed[workspace];
        let used = listed.dependencies.iter();
        let used = used.filter(|name| names.contains(*name));
        listed.used.extend(used.cloned());
    }

    /// Whether any package that the project needs is installed.
    pub fn is_any_installed(&self) -> bool {
        let mut listed = self.listed.iter();
        let mut is_empty = true;
        listed.any(|listed| {
            let mut names = listed.dependencies.iter().chain(&listed.dev);
            names.any(|name| {
                is_empty = false;
                find_installed(name, &listed.workspace.dir, &self.cache).is_some()
            })
        }) || is_empty
    }

    /// Records uses that aren't imports. The closest package that needs it
    /// counts, and it doesn't only have it as a peer dependency.
    pub fn credit_names(&mut self, workspace: usize, names: impl IntoIterator<Item = String>) {
        for name in names {
            self.credit_name(workspace, &name);
        }
    }

    /// Returns the workspace that lists the package, if its use is new.
    fn credit_name(&mut self, workspace: usize, name: &str) -> Option<usize> {
        let mut around = self.listed[workspace].around.iter().copied();
        let index = around.find(|index| self.listed[*index].needs(name))?;
        let listed = &mut self.listed[index];
        // Packages with their own types don't need others.
        let is_redundant = typed_by(name).is_some_and(|name| listed.with_types.contains(&name));
        (!is_redundant && listed.used.insert(name.to_string())).then_some(index)
    }

    /// Using a package also uses the peer and optional dependencies it has.
    pub fn credit_implied(&mut self) {
        let listed = self.listed.iter().enumerate();
        let used = listed.flat_map(|(index, listed)| {
            let used = listed.used.iter();
            used.map(move |name| (index, name.clone()))
        });
        let mut used: Vec<(usize, String)> = used.collect();
        while let Some((workspace, name)) = used.pop() {
            let dir = &self.listed[workspace].workspace.dir;
            let mut implied = match find_installed(&name, dir, &self.cache) {
                Some(installed) => [&installed.peers[..], &installed.optional].concat(),
                None => self.locked.get(&name).map_or(Vec::new(), |manifest| {
                    let sections = ["peerDependencies", "optionalDependencies"];
                    sections.map(|section| keys(manifest, section)).concat()
                }),
            };
            if !knows_companions(&name, dir) {
                implied.extend(companions_of(&name).iter().map(ToString::to_string));
            }
            let types: Vec<String> = implied.iter().filter_map(|name| types_for(name)).collect();
            implied.extend(types);
            for name in implied {
                if let Some(workspace) = self.credit_name(workspace, &name) {
                    used.push((workspace, name));
                }
            }
        }
    }

    /// The packages that a workspace and those around it need.
    pub fn listed_around(&self, workspace: usize) -> Vec<String> {
        let around = self.listed[workspace].around.iter();
        let names = around.flat_map(|index| {
            let listed = &self.listed[*index];
            listed.dependencies.iter().chain(&listed.dev).cloned()
        });
        let mut seen = HashSet::new();
        names.filter(|name| seen.insert(name.clone())).collect()
    }

    /// The packages that a workspace needs and nothing is known to use.
    pub fn unused(&self) -> HashSet<String> {
        let unused = self.listed.iter().flat_map(|listed| {
            let names = listed.dependencies.iter().chain(&listed.dev);
            names.filter(|name| !listed.is_used(name, &mut HashSet::new()))
        });
        unused.cloned().collect()
    }

    /// Finds unused dependencies, and optional peer dependencies that are used.
    pub fn find_issues(&self, root: &str) -> Vec<Issue> {
        let listed = self.listed.par_iter();
        let listed = listed.filter(|listed| listed.workspace.is_included);
        let issues = listed.flat_map_iter(|listed| {
            let mut unused = Vec::new();
            for name in &listed.production {
                if !listed.is_used(name, &mut HashSet::new()) {
                    unused.push(("dependencies", name));
                }
            }
            for name in &listed.dev {
                // It's not needed twice.
                if listed.dependencies.contains(name) || !listed.is_used(name, &mut HashSet::new())
                {
                    unused.push(("devDependencies", name));
                }
            }
            for name in &listed.optional_peers {
                let is_listed = listed.dependencies.contains(name) || listed.dev.contains(name);
                if listed.used.contains(name) && !is_listed {
                    unused.push(("optionalPeerDependencies", name));
                }
            }
            let file = join(&listed.workspace.dir, "package.json");
            let source = match unused.is_empty() {
                true => String::new(),
                false => fs::read_to_string(&file).unwrap_or_default(),
            };
            let file = relative(root, &file).unwrap_or(&file).to_string();
            unused.into_iter().map(move |(kind, name)| {
                let section = match kind {
                    "optionalPeerDependencies" => "peerDependencies",
                    kind => kind,
                };
                Issue {
                    workspace: None,
                    kind,
                    file: file.clone(),
                    symbol: name.clone(),
                    parent: None,
                    symbol_kind: "unknown",
                    position: locate(&source, &[section, name])
                        .or_else(|| locate(&source, &["peerDependencies", name]))
                        .unwrap_or_default(),
                    symbols: Vec::new(),
                }
            })
        });
        issues.collect()
    }
}

impl<'w> Listed<'w> {
    fn new(workspace: &'w Workspace, around: Vec<usize>, cache: &Cache, mode: Mode) -> Self {
        let manifest = &workspace.manifest;
        let dependencies = keys(manifest, "dependencies");
        let dev = keys(manifest, "devDependencies");
        let peers = keys(manifest, "peerDependencies");
        let optional = keys(manifest, "optionalDependencies");
        let mut listed = Self {
            workspace,
            name: workspace.package_name(),
            around,
            hosts: HashMap::new(),
            binaries: HashMap::new(),
            with_types: HashSet::new(),
            not_installed: Vec::new(),
            used: HashSet::new(),
            all: [&dependencies, &dev, &peers, &optional]
                .into_iter()
                .flatten()
                .cloned()
                .collect(),
            optional_peers: Vec::new(),
            production: dependencies.clone(),
            dependencies,
            dev,
        };
        // A package needs its own peers to try itself out.
        let is_peer = |name: &&String| peers.contains(name);
        listed
            .used
            .extend(listed.dev.iter().filter(is_peer).cloned());
        if let Some(imports) = manifest.get("imports") {
            listed.credit_imports(imports);
        }
        for name in listed.all.clone() {
            let is_development = listed.dev.contains(&name)
                && ![&listed.dependencies, &peers, &optional]
                    .iter()
                    .any(|names| names.contains(&name));
            if mode.is_production() && is_development {
                continue;
            }
            let Some(installed) = find_installed(&name, &workspace.dir, cache) else {
                if optional.contains(&name) {
                    listed.not_installed.push(name);
                }
                continue;
            };
            for binary in &installed.binaries {
                let packages = listed.binaries.entry(binary.clone()).or_default();
                packages.insert(name.clone());
            }
            for peer in &installed.peers {
                let hosts = listed.hosts.entry(peer.clone()).or_default();
                hosts.push(name.clone());
            }
            if installed.has_types && !name.starts_with("@types/") {
                listed.with_types.insert(name);
            }
        }
        let meta = manifest.get("peerDependenciesMeta");
        let is_optional = |name: &String| {
            let meta = meta.and_then(|meta| meta.get(name)?.get("optional")?.as_bool());
            meta == Some(true)
        };
        let (optional, required) = peers.into_iter().partition(is_optional);
        listed.optional_peers = optional;
        if mode.is_strict() {
            let required: Vec<String> = required;
            listed.production.extend(required);
        }
        listed
    }

    /// `imports` can lead to other packages.
    fn credit_imports(&mut self, target: &Value) {
        match target {
            Value::String(target) => {
                if let Some(name) = package_of(target) {
                    self.used.insert(name.to_string());
                }
            }
            Value::Array(targets) => targets
                .iter()
                .for_each(|target| self.credit_imports(target)),
            Value::Object(targets) => {
                targets
                    .values()
                    .for_each(|target| self.credit_imports(target));
            }
            _ => {}
        }
    }

    fn needs(&self, name: &str) -> bool {
        let mut names = self.dependencies.iter().chain(&self.dev);
        names.any(|other| other == name)
    }

    /// Whether the package or one that needs it is in use.
    fn is_used(&self, name: &str, seen: &mut HashSet<String>) -> bool {
        if self.used.contains(name) {
            return true;
        }
        if !seen.insert(name.to_string()) {
            return false;
        }
        let hosts = |name: &str| self.hosts.get(name).cloned().unwrap_or_default();
        let hosts = match typed_by(name) {
            Some(typed) if matches!(typed.as_str(), "node" | "bun" | "jest") => return true,
            Some(typed) if self.with_types.contains(&typed) => return false,
            Some(typed) => [hosts(name), hosts(&typed)].concat(),
            None => hosts(name),
        };
        hosts.iter().any(|host| self.is_used(host, seen))
    }
}

/// The issue for a package that isn't listed.
pub fn unlisted(file: &str, name: &str, position: Position) -> Issue {
    Issue {
        workspace: None,
        kind: "unlisted",
        file: file.to_string(),
        symbol: name.to_string(),
        parent: None,
        symbol_kind: "unknown",
        position,
        symbols: Vec::new(),
    }
}
