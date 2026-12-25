//! Finds the files of a project, and which of them are in use.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::Path,
    sync::Mutex,
};

use ignore::{WalkBuilder, WalkState};
use rayon::iter::{
    IndexedParallelIterator, IntoParallelIterator, IntoParallelRefIterator, ParallelIterator,
};
use serde_json::Value;

use crate::package::keys;

use super::{
    calls::{self, Base, Pattern, Tool},
    catalog,
    config::{Config, Mode, Workspace, EXTENSIONS},
    cycles, gitignore,
    glob::{escape, Glob, Globs},
    graph::{Graph, Node},
    imports::{self, Import, Kind, Module},
    issues::{self, Ignored, Issue, Settings, Symbol},
    lines::Position,
    manifest,
    packages::{self, Packages, Reference},
    path::{dirname, extension, is_declaration, is_in_node_modules, join, relative, to_text},
    resolve::{package_of, without_extension, Resolver, Scope, Target, ALIASES},
    scripts,
    tsconfig::{self, SourceMap, TsConfig},
};

pub struct Report {
    pub issues: Vec<Issue>,
    /// How many files are in use.
    pub analyzed: usize,
    /// How many files the project has.
    pub total: usize,
}

pub fn find_issues(
    root: &str,
    config: &Config,
    workspaces: &[Workspace],
    settings: &Settings,
) -> Report {
    let files = list_files(root);
    let mut entries: HashSet<String> = config.file.iter().cloned().collect();
    let mut project = HashSet::new();
    let mut scopes = Vec::new();
    // Entries that have to use what they export, unlike those of a tool.
    let mut own_entries: HashSet<String> = HashSet::new();
    let read = workspaces.par_iter();
    let read = read.map(|workspace| read_workspace(root, workspace, &files, config.mode));
    for (workspace, found) in workspaces.iter().zip(read.collect::<Vec<_>>()) {
        if workspace.has_own_entries {
            own_entries.extend(found.configured);
        }
        entries.extend(found.entries);
        project.extend(found.project);
        scopes.push(found.scope);
    }
    let is_accepted = |file: &String| EXTENSIONS.contains(&extension(file));
    entries.retain(is_accepted);
    project.retain(is_accepted);
    project.extend(entries.iter().cloned());

    let resolver = Resolver::new(scopes);
    let mut packages = Packages::new(workspaces, config.mode);
    let mut scripts = scripts::read(root, config, workspaces, &files, &resolver, &mut packages);
    entries.retain(|file| !scripts.development.contains(file));
    let started = std::mem::take(&mut scripts.entries).into_iter();
    let started: HashSet<String> = started.filter(is_accepted).collect();
    entries.extend(started.iter().cloned());
    project.extend(started.iter().cloned());
    let code = scripts::CodeReader::new(root, config, workspaces, &files, &resolver);
    let mut follower = Follower {
        root,
        workspaces,
        files: &files,
        resolver: &resolver,
        tools: calls::find_tools(workspaces),
        code,
        entries,
        project,
        started,
        packages: &mut packages,
        scripts: &mut scripts,
    };
    let (modules, subpaths) = follower.follow();
    let Follower {
        entries,
        project,
        mut started,
        ..
    } = follower;
    started.retain(|file| !own_entries.contains(file));
    let used: HashMap<&String, usize> = modules.keys().zip(0..).collect();
    let unused: Vec<&String> = project
        .par_iter()
        .filter(|file| !used.contains_key(file) && !is_ambient(file))
        .collect();
    let analyzed = project
        .iter()
        .filter(|file| used.contains_key(file))
        .count();
    let total = analyzed + unused.len();

    let is_ignored = Ignored::new(config, workspaces);
    let mut issues: Vec<Issue> = Vec::new();
    if settings.kinds.contains("files") {
        let unused = unused.into_iter();
        let unused = unused.filter(|file| !scripts.development.contains(*file));
        let unused = unused.filter_map(|file| relative(root, file));
        issues.extend(unused.map(|file| Issue {
            kind: "files",
            file: file.to_string(),
            symbol: file.to_string(),
            parent: None,
            symbol_kind: "unknown",
            position: Position::default(),
            symbols: Vec::new(),
        }));
    }
    let mut deepest: Vec<&Workspace> = workspaces.iter().collect();
    deepest.sort_by_key(|workspace| std::cmp::Reverse(workspace.dir.len()));
    if settings.has("unresolved") {
        issues.extend(find_unresolved(root, config, &deepest, &modules, settings));
    }
    if settings.has("cycles") {
        issues.extend(find_cycles(root, config, &modules, &is_ignored));
    }
    let mut known = HashSet::new();
    if settings.has("unlisted") {
        let unlisted = scripts
            .issues
            .iter()
            .filter(|issue| issue.kind == "unlisted");
        known.extend(unlisted.map(|issue| (issue.file.clone(), issue.symbol.clone())));
    }
    issues.extend(
        scripts
            .issues
            .into_iter()
            .filter(|issue| settings.has(issue.kind)),
    );
    if settings.needs_packages() {
        let found = find_packages(
            root,
            config,
            workspaces,
            &modules,
            &project,
            settings,
            &mut packages,
        );
        // The commands of a file can need the same package.
        let is_known = |issue: &Issue| {
            issue.kind == "unlisted" && known.contains(&(issue.file.clone(), issue.symbol.clone()))
        };
        let found = found.into_iter().filter(|issue| !is_known(issue));
        issues.extend(found.filter(|issue| settings.has(issue.kind)));
    }
    if settings.has("subpaths") {
        issues.extend(find_subpaths(root, workspaces, &subpaths));
    }
    if settings.has("catalog") || settings.has("catalogReferences") {
        let found = catalog::find_issues(root, workspaces, scripts.catalogs).into_iter();
        issues.extend(found.filter(|issue| settings.has(issue.kind)));
    }
    if settings.needs_exports() {
        let paths: Vec<String> = modules.keys().cloned().collect();
        let graph = connect(modules, &entries, &started);
        let found = paths.par_iter().enumerate().flat_map_iter(|(index, path)| {
            let mut workspaces = deepest.iter();
            let workspace = workspaces.find(|workspace| relative(&workspace.dir, path).is_some());
            let file = relative(root, path);
            let found = workspace.zip(file).map(|(workspace, file)| {
                issues::find_in_file(&graph, index, file, workspace, settings)
            });
            found.unwrap_or_default()
        });
        issues.extend(found.collect::<Vec<_>>());
    }
    // Imports can lead to files that aren't part of the project.
    issues.retain(|issue| {
        let is_module = EXTENSIONS.contains(&extension(&issue.file));
        (!is_module || project.contains(&join(root, &issue.file)))
            && !is_ignored.has(issue.kind, &issue.file)
    });
    issues.sort_by(|a, b| (&a.file, a.position).cmp(&(&b.file, b.position)));
    Report {
        issues,
        analyzed,
        total,
    }
}

/// Finds unused, unlisted and optional dependencies.
fn find_packages(
    root: &str,
    config: &Config,
    workspaces: &[Workspace],
    modules: &BTreeMap<String, Followed>,
    project: &HashSet<String>,
    settings: &Settings,
    packages: &mut Packages,
) -> Vec<Issue> {
    let ignored = packages::Ignored::new(config, workspaces, "ignoreDependencies");
    let mut issues = Vec::new();
    for (path, followed) in modules {
        let Some((workspace, file)) = packages.owner(path).zip(relative(root, path)) else {
            continue;
        };
        if !project.contains(path) && !gitignore::is_ignored(path) {
            continue;
        }
        let imports = &followed.module.imports;
        let mut references = Vec::new();
        for UsedPackage {
            import,
            name,
            is_installed,
        } in &followed.packages
        {
            let import = &imports[*import];
            references.push((name.as_str(), true, *is_installed, import, import.position));
        }
        for index in &followed.files {
            let import = &imports[*index];
            let name = package_of(&import.specifier);
            if let Some(name) = name.filter(|name| packages.is_known(workspace, name)) {
                references.push((name, false, true, import, import.first));
            }
        }
        let mut seen = HashSet::new();
        for (name, is_external, is_installed, import, position) in references {
            let is_listed = packages.credit(
                workspace,
                Reference {
                    name,
                    is_type_only: import.is_type_only,
                    is_installed,
                    is_development: is_external && import.is_type_only && config.mode.is_strict(),
                    is_caught: import.is_caught,
                },
            );
            let is_tagged = !import.tags.is_empty() && settings.is_ignored(&import.tags);
            if !is_listed
                && !is_tagged
                && !ignored.has_package(workspace, name)
                && seen.insert(name)
            {
                issues.push(packages::unlisted(file, name, position));
            }
        }
    }
    issues.extend(packages.find_issues(root).into_iter().filter(|issue| {
        let workspace = packages.owner(&join(root, &issue.file));
        !workspace.is_some_and(|workspace| {
            // TypeScript isn't needed twice either.
            let is_repeated = issue.kind == "devDependencies"
                && keys(&workspaces[workspace].manifest, "dependencies").contains(&issue.symbol);
            match is_repeated {
                true => ignored.has(workspace, &issue.symbol),
                false => ignored.has_package(workspace, &issue.symbol),
            }
        })
    }));
    issues
}

/// Finds subpaths of `imports` and `exports` that nothing uses.
fn find_subpaths(root: &str, workspaces: &[Workspace], used: &UsedSubpaths) -> Vec<Issue> {
    let mut issues = Vec::new();
    for workspace in workspaces {
        let is_unused = |key: &str| !used.contains(&(workspace.dir.clone(), key.to_string()));
        let get = |section: &str| workspace.manifest.get(section);
        let imports = get("imports")
            .and_then(Value::as_object)
            .into_iter()
            .flatten();
        let imports = imports.filter(|(key, _)| key.starts_with('#'));
        let mut unused: Vec<(&str, &str)> = imports
            .filter(|(key, value)| !value.is_null() && is_unused(key))
            .map(|(key, _)| ("imports", key.as_str()))
            .collect();
        if let (true, Some(exports)) = (workspace.reports_subpaths, get("exports")) {
            let map = exports.as_object().into_iter().flatten();
            let mut subpaths: Vec<(&str, &Value)> = map
                .filter(|(key, _)| key.starts_with('.'))
                .map(|(key, value)| (key.as_str(), value))
                .collect();
            if subpaths.is_empty() {
                subpaths.push((".", exports));
            }
            let is_module = |value: &Value| {
                let mut targets = Vec::new();
                collect_texts(value, &mut targets);
                targets.iter().any(|target| {
                    let extension = extension(target);
                    extension.is_empty() || EXTENSIONS.contains(&extension)
                })
            };
            subpaths.retain(|(key, value)| is_unused(key) && is_module(value));
            unused.extend(subpaths.into_iter().map(|(key, _)| ("exports", key)));
        }
        if unused.is_empty() {
            continue;
        }
        let file = join(&workspace.dir, "package.json");
        let source = fs::read_to_string(&file).unwrap_or_default();
        for (section, key) in unused {
            let position = manifest::locate(&source, &[section, key]);
            let position = position.or_else(|| manifest::locate(&source, &[section]));
            issues.push(Issue {
                kind: "subpaths",
                file: relative(root, &file).unwrap_or(&file).to_string(),
                symbol: key.to_string(),
                parent: None,
                symbol_kind: "unknown",
                position: position.unwrap_or_default(),
                symbols: Vec::new(),
            });
        }
    }
    issues
}

/// Finds imports of files that don't exist.
fn find_unresolved(
    root: &str,
    config: &Config,
    deepest: &[&Workspace],
    modules: &BTreeMap<String, Followed>,
    settings: &Settings,
) -> Vec<Issue> {
    let mut issues = Vec::new();
    for (path, followed) in modules
        .iter()
        .filter(|(_, followed)| !followed.missing.is_empty())
    {
        let mut workspaces = deepest.iter();
        let workspace = workspaces.find(|workspace| relative(&workspace.dir, path).is_some());
        let Some((workspace, file)) = workspace.zip(relative(root, path)) else {
            continue;
        };
        let ignored = config.ignored_names(&workspace.name, "ignoreUnresolved");
        let ignored: Vec<_> = ignored.into_iter().filter_map(issues::to_pattern).collect();
        let mut seen = HashSet::new();
        for import in followed
            .missing
            .iter()
            .map(|index| &followed.module.imports[*index])
        {
            let specifier = &import.specifier;
            if !import.tags.is_empty() && settings.is_ignored(&import.tags)
                || ignored.iter().any(|pattern| pattern.is_match(specifier))
                || !seen.insert(specifier)
                || is_generated(path, specifier)
            {
                continue;
            }
            issues.push(Issue {
                kind: "unresolved",
                file: file.to_string(),
                symbol: specifier.clone(),
                parent: None,
                symbol_kind: "unknown",
                position: import.position,
                symbols: Vec::new(),
            });
        }
    }
    issues
}

/// Whether Git ignores the missing file, so something makes it.
fn is_generated(file: &str, specifier: &str) -> bool {
    let path = join(dirname(file), specifier);
    let extension = extension(specifier);
    let others = ALIASES.iter().find(|(name, _)| *name == extension);
    let base = path.strip_suffix(extension).unwrap_or(&path);
    let mut others = others.into_iter().flat_map(|(_, others)| *others);
    gitignore::is_ignored(&path)
        || others.any(|other| gitignore::is_ignored(&format!("{base}{other}")))
}

fn find_cycles(
    root: &str,
    config: &Config,
    modules: &BTreeMap<String, Followed>,
    is_ignored: &Ignored,
) -> Vec<Issue> {
    let settings = config.get("cycles");
    let get = |key: &str| settings.and_then(|settings| settings.get(key));
    let follows_dynamic = get("dynamicImports").and_then(Value::as_bool) == Some(true);
    let paths: Vec<&String> = modules.keys().collect();
    let index: HashMap<&String, usize> = modules.keys().zip(0..).collect();
    // For each file, the files it imports with the import that comes first.
    let edges = modules.values().map(|followed| {
        let mut edges: BTreeMap<usize, &Import> = BTreeMap::new();
        for (import, target) in followed.module.imports.iter().zip(&followed.targets) {
            let is_runtime = !import.is_type_only
                && import.kind == Kind::Import
                && (follows_dynamic || !import.is_dynamic);
            let target = target.as_ref().and_then(|target| index.get(target));
            if let Some(target) = target.filter(|_| is_runtime) {
                let first = edges.entry(*target).or_insert(import);
                if import.first < first.first {
                    *first = import;
                }
            }
        }
        edges
    });
    let edges: Vec<_> = edges.collect();
    let successors: Vec<Vec<usize>> = edges
        .iter()
        .map(|to| to.keys().copied().collect())
        .collect();

    let allowed = get("allow").and_then(Value::as_array).into_iter().flatten();
    let allowed: HashSet<Vec<&str>> = allowed
        .filter_map(|path| {
            let mut path: Vec<&str> = path.as_array()?.iter().filter_map(Value::as_str).collect();
            if path.len() > 1 && path.first() == path.last() {
                path.pop();
            }
            let first = (0..path.len()).min_by_key(|index| path[*index])?;
            path.rotate_left(first);
            Some(path)
        })
        .collect();

    let name = |file: usize| relative(root, paths[file]).unwrap_or(paths[file]);
    let found = cycles::find(&successors)
        .into_iter()
        .filter_map(|mut cycle| {
            if allowed.contains(&cycle.iter().map(|file| name(*file)).collect::<Vec<_>>()) {
                return None;
            }
            // The first file that isn't ignored gets the issue.
            let owners = (0..cycle.len()).filter(|at| !is_ignored.has("cycles", name(cycle[*at])));
            let owner = owners.min_by_key(|at| cycle[*at])?;
            cycle.rotate_left(owner);
            let symbols = cycle.iter().enumerate().map(|(at, file)| {
                let import = edges[*file][&cycle[(at + 1) % cycle.len()]];
                Symbol {
                    name: name(*file).to_string(),
                    position: import.first,
                    import: Some((import.name_of_kind(), import.specifier.clone())),
                }
            });
            let names: Vec<&str> = cycle.iter().map(|file| name(*file)).collect();
            Some(Issue {
                kind: "cycles",
                file: name(cycle[0]).to_string(),
                symbol: names.join(" → "),
                parent: None,
                symbol_kind: "unknown",
                position: Position::default(),
                symbols: symbols.collect(),
            })
        });
    found.collect()
}

struct UsedPackage {
    import: usize,
    name: String,
    is_installed: bool,
}

/// A module, and the file that each of its imports resolves to.
struct Followed {
    module: Module,
    targets: Vec<Option<String>>,
    /// The imports of files that don't exist.
    missing: Vec<usize>,
    /// The imports of files of the project, also those that aren't modules.
    files: Vec<usize>,
    /// The imports of packages.
    packages: Vec<UsedPackage>,
}

/// Tools use what the files they start export, so that isn't looked at.
fn connect(
    modules: BTreeMap<String, Followed>,
    entries: &HashSet<String>,
    started: &HashSet<String>,
) -> Graph {
    let index: HashMap<String, usize> = modules.keys().cloned().zip(0..).collect();
    let mut links = Vec::new();
    let nodes = modules.into_iter().map(|(path, mut followed)| {
        let imports = std::mem::take(&mut followed.module.imports);
        let imports = imports.into_iter().zip(followed.targets);
        links.push(imports.filter_map(|(import, target)| Some((index[&target?], import.uses))));
        let is_opaque = started.contains(&path);
        if is_opaque {
            followed.module.exports.clear();
            followed.module.duplicates.clear();
        }
        Node {
            is_opaque,
            is_entry: entries.contains(&path),
            module: followed.module,
            links: None,
        }
    });
    let mut graph = Graph {
        nodes: nodes.collect(),
    };
    for (by, imports) in links.into_iter().enumerate() {
        for (target, uses) in imports {
            graph.add_import(target);
            for used in uses {
                graph.add(target, used, by);
            }
        }
    }
    graph
}

struct Found {
    entries: Vec<String>,
    /// The entries that patterns of the configuration match.
    configured: Vec<String>,
    project: Vec<String>,
    scope: Scope,
}

fn read_workspace(root: &str, workspace: &Workspace, files: &[String], mode: Mode) -> Found {
    let tsconfig = tsconfig::read(&workspace.dir).unwrap_or_default();
    let entry = workspace.entry_globs(mode);
    let published = Globs::new(manifest_entries(
        root,
        workspace,
        &tsconfig.source_maps,
        files,
    ));
    let declared = declarations(root, &tsconfig);
    let project = workspace.project_globs(mode);

    let find = |is_wanted: &(dyn Fn(&String) -> bool + Sync)| -> Vec<String> {
        let found = files.par_iter().filter(|file| is_wanted(file));
        found.map(|file| join(root, file)).collect()
    };
    let is_entry = |file: &String| {
        entry.matches(file)
            || published.matches(file)
            || is_declaration(file) && declared.matches(file)
    };
    let mut paths = tsconfig::resolve_paths(&workspace.paths, &workspace.dir);
    paths.extend(tsconfig.paths);
    let get = |key: &str| workspace.manifest.get(key);
    Found {
        entries: find(&is_entry),
        configured: match workspace.has_own_entries {
            true => find(&|file| entry.matches(file)),
            false => Vec::new(),
        },
        project: find(&|file| project.matches(file)),
        scope: Scope {
            dir: workspace.dir.clone(),
            package: get("name").and_then(Value::as_str).map(String::from),
            aliases: aliases_of(&workspace.manifest),
            exports: get("exports").cloned().unwrap_or_default(),
            imports: get("imports").cloned().unwrap_or_default(),
            paths,
            source_maps: tsconfig.source_maps,
        },
    }
}

/// Finds dependencies whose version names another package.
fn aliases_of(manifest: &Value) -> HashMap<String, String> {
    let kinds = [
        "dependencies",
        "devDependencies",
        "peerDependencies",
        "optionalDependencies",
    ];
    let versions = kinds
        .iter()
        .filter_map(|kind| manifest.get(kind)?.as_object());
    let aliases = versions.flatten().filter_map(|(alias, version)| {
        let version = version.as_str()?.strip_prefix("workspace:")?;
        let name = package_of(version).filter(|name| name.len() < version.len())?;
        (name != alias).then(|| (alias.clone(), name.to_string()))
    });
    aliases.collect()
}

/// The directory of a package, and a key in its `exports` or `imports`.
type UsedSubpaths = HashSet<(String, String)>;

/// Follows what files use to other files.
struct Follower<'r, 'w> {
    root: &'r str,
    workspaces: &'r [Workspace],
    files: &'r [String],
    resolver: &'r Resolver,
    tools: HashSet<Tool>,
    code: scripts::CodeReader<'r>,
    entries: HashSet<String>,
    project: HashSet<String>,
    /// Entries that aren't in the configuration, but something runs or loads.
    started: HashSet<String>,
    packages: &'r mut Packages<'w>,
    scripts: &'r mut scripts::Found,
}

impl Follower<'_, '_> {
    /// Finds the files that the commands and patterns in a module lead to.
    fn start(&mut self, file: &str, module: &Module) -> Vec<String> {
        let calls = &module.calls;
        let scripts = calls
            .scripts
            .iter()
            .filter(|(tool, _)| self.tools.contains(tool));
        let scripts: Vec<&str> = scripts.map(|(_, script)| script.as_str()).collect();
        if !scripts.is_empty() {
            self.code.read(file, &scripts, self.packages, self.scripts);
        }
        let mut entries = std::mem::take(&mut self.scripts.entries);
        let mut found = Vec::new();
        let patterns = calls.patterns.iter();
        for pattern in patterns.filter(|pattern| self.tools.contains(&pattern.tool)) {
            let files = self.expand(file, pattern);
            match pattern.is_text {
                true => found.extend(files),
                false => entries.extend(files),
            }
        }
        let is_wanted =
            |file: &String| EXTENSIONS.contains(&extension(file)) && !is_in_node_modules(file);
        entries.retain(is_wanted);
        found.retain(is_wanted);
        for entry in &entries {
            self.project.insert(entry.clone());
            self.entries.insert(entry.clone());
            self.started.insert(entry.clone());
        }
        entries.extend(found);
        entries
    }

    /// Finds the files that patterns in a file stand for.
    fn expand(&self, file: &str, pattern: &Pattern) -> Vec<String> {
        let dir = dirname(file);
        let owner = self.packages.owner(file);
        let workspace = owner.map_or(self.root, |index| &self.workspaces[index].dir);
        let base = match &pattern.base {
            Base::File => dir.to_string(),
            Base::Workspace(dir) => join(workspace, dir),
            Base::Import(name) if name.starts_with(['.', '/']) => join(dir, name),
            Base::Import(name) => {
                let mut dirs = self.resolver.expand(name, dir).into_iter();
                match dirs.find(|dir| dir != name && Path::new(dir).exists()) {
                    Some(dir) => dir.trim_end_matches('/').to_string(),
                    None => return Vec::new(),
                }
            }
        };
        let globs = pattern.globs.iter().flat_map(|glob| {
            let (mark, glob) = match glob.strip_prefix('!') {
                Some(glob) => ("!", glob),
                None => ("", glob.as_str()),
            };
            let globs = match (&pattern.base, glob.strip_prefix('/')) {
                (Base::File, Some(glob)) => vec![join(&escape(workspace), glob)],
                (Base::File, None) => {
                    let globs = self.resolver.expand(glob, dir).into_iter();
                    // Aliases lead to paths, where the root isn't a pattern.
                    let globs = globs.map(|glob| match relative(self.root, &glob) {
                        Some(path) => join(&escape(self.root), path),
                        None => glob,
                    });
                    globs.collect()
                }
                _ => vec![glob.to_string()],
            };
            let globs = globs.into_iter().map(|glob| join(&escape(&base), &glob));
            let root = escape(self.root);
            let globs = globs.filter_map(move |glob| relative(&root, &glob).map(String::from));
            globs.map(move |glob| format!("{mark}{glob}"))
        });
        let globs = Globs::new(globs);
        let files = self.files.iter().filter(|file| globs.matches(file));
        let files = files.map(|file| join(self.root, file));
        let files = files.filter(|file| match (&pattern.filter, relative(&base, file)) {
            (Some(filter), Some(path)) => filter.is_match(&format!("./{path}")),
            _ => true,
        });
        files.collect()
    }

    /// Follows the imports, one level at a time.
    fn follow(&mut self) -> (BTreeMap<String, Followed>, UsedSubpaths) {
        let resolver = self.resolver;
        let mut subpaths = UsedSubpaths::new();
        // The same import in the same directory is about the same subpath.
        let mut seen_specifiers = HashSet::new();
        let mut seen = self.entries.clone();
        let mut modules = BTreeMap::new();
        let mut level: Vec<String> = self.entries.iter().cloned().collect();
        while !level.is_empty() {
            let found = level.into_par_iter().map(|file| {
                let source = fs::read(&file).unwrap_or_default();
                let module = imports::find(&file, &String::from_utf8_lossy(&source));
                let module = module.unwrap_or_default();
                let mut missing = Vec::new();
                let mut packages = Vec::new();
                let mut files = Vec::new();
                let imports = module.imports.iter().enumerate();
                let targets = imports.map(|(index, import)| {
                    match resolver.resolve(&import.specifier, &file) {
                        Target::File(path) => {
                            files.push(index);
                            return EXTENSIONS.contains(&extension(&path)).then_some(path);
                        }
                        Target::Declaration(path) if import.is_type_only => {
                            files.push(index);
                            return Some(path);
                        }
                        Target::Missing | Target::Declaration(_)
                            if !import.is_optional && import.kind != Kind::Augment =>
                        {
                            missing.push(index);
                        }
                        Target::Package { name, is_installed }
                            if (is_installed || !import.is_optional)
                                && import.kind != Kind::Augment =>
                        {
                            packages.push(UsedPackage {
                                import: index,
                                name,
                                is_installed,
                            });
                        }
                        _ => {}
                    }
                    None
                });
                let targets = targets.collect();
                let followed = Followed {
                    module,
                    targets,
                    missing,
                    files,
                    packages,
                };
                (file, followed)
            });
            level = Vec::new();
            for (file, followed) in found.collect::<Vec<_>>() {
                for (import, target) in followed.module.imports.iter().zip(&followed.targets) {
                    let key = (dirname(&file).to_string(), import.specifier.clone());
                    let is_relative = import.specifier.starts_with('.');
                    if !is_relative && seen_specifiers.insert(key) {
                        let found = resolver.subpath(&import.specifier, &file, target.as_deref());
                        if let Some(subpath) = found {
                            for file in subpath.files {
                                let is_wanted = EXTENSIONS.contains(&extension(&file))
                                    && !is_in_node_modules(&file)
                                    && !self.entries.contains(&file);
                                if is_wanted && !gitignore::is_ignored(&file) {
                                    self.project.insert(file.clone());
                                    self.entries.insert(file.clone());
                                    if seen.insert(file.clone()) {
                                        level.push(file);
                                    }
                                }
                            }
                            subpaths.insert((subpath.dir, subpath.key));
                        }
                    }
                    let Some(target) = target else {
                        continue;
                    };
                    if import.kind == Kind::Entry {
                        self.started.insert(target.clone());
                        self.project.insert(target.clone());
                        self.entries.insert(target.clone());
                    }
                    if seen.insert(target.clone()) {
                        level.push(target.clone());
                    }
                }
                if self.project.contains(&file) {
                    let found = self.start(&file, &followed.module).into_iter();
                    level.extend(found.filter(|file| seen.insert(file.clone())));
                }
                modules.insert(file, followed);
            }
        }
        (modules, subpaths)
    }
}

/// Declares globals, so nothing has to import it.
fn is_ambient(file: &str) -> bool {
    is_declaration(file)
        && fs::read_to_string(file)
            .ok()
            .and_then(|source| imports::find(file, &source))
            .is_some_and(|imports| !imports.has_exports)
}

/// The files Git doesn't ignore, relative to the root.
fn list_files(root: &str) -> Vec<String> {
    let walk = WalkBuilder::new(root)
        .hidden(false)
        .ignore(false)
        .git_global(false)
        .require_git(false)
        .filter_entry(|entry| {
            let name = entry.file_name();
            name != "node_modules" && name != ".git"
        })
        .build_parallel();
    let files = Mutex::new(Vec::new());
    walk.run(|| {
        Box::new(|entry| {
            if let Ok(entry) = entry {
                let is_file = entry.file_type().is_some_and(|kind| kind.is_file());
                let path = to_text(entry.path());
                if let (true, Some(path)) = (is_file, relative(root, &path)) {
                    files.lock().unwrap().push(path.to_string());
                }
            }
            WalkState::Continue
        })
    });
    files.into_inner().unwrap()
}

/// The declaration files that `tsconfig.json` includes.
fn declarations(root: &str, config: &TsConfig) -> Globs {
    let to_relative = |pattern: &String| relative(root, pattern).map(String::from);
    let include = config.include.iter().chain(&config.files);
    let include: Vec<String> = include.filter_map(to_relative).collect();
    let exclude = config.exclude.iter().filter_map(to_relative);
    let exclude = exclude.map(|pattern| format!("!{pattern}"));
    Globs::new(include.into_iter().chain(exclude))
}

/// Patterns for what `package.json` publishes. Output stands for its source.
fn manifest_entries(
    root: &str,
    workspace: &Workspace,
    maps: &[SourceMap],
    files: &[String],
) -> Vec<String> {
    let dir = &workspace.dir;
    let extensions: Vec<&str> = EXTENSIONS.iter().map(|name| &name[1..]).collect();
    let extensions = extensions.join(",");
    let targets = manifest_targets(workspace).into_iter();
    let patterns = targets.filter_map(|target| {
        let mark = if target.starts_with('!') { "!" } else { "" };
        let target = &target[mark.len()..];
        let dir = escape(dir);
        let path = join(&dir, target.trim_start_matches('/'));
        let mut sources = maps.iter().filter(|map| map.src_dir != map.out_dir);
        let sources = sources.by_ref().filter_map(|map| {
            let rest = relative(&map.out_dir, &path)?;
            let stem = without_extension(rest);
            let source = join(&escape(&map.src_dir), stem);
            let source = relative(root, &source)?.to_string();
            Some(match stem == rest {
                true => source,
                false => format!("{source}.{{{extensions}}}"),
            })
        });
        let sources: Vec<String> = sources.collect();
        let existing = sources.iter().find(|source| {
            let globs = Globs::new([source]);
            sources.len() > 1 && files.iter().any(|file| globs.matches(file))
        });
        let source = existing.or(sources.first()).cloned();
        let pattern = source.or_else(|| relative(root, &path).map(String::from))?;
        Some(format!("{mark}{pattern}"))
    });
    patterns.collect()
}

fn manifest_targets(workspace: &Workspace) -> Vec<String> {
    let manifest = &workspace.manifest;
    let mut targets = Vec::new();
    for key in ["main", "module", "browser", "bin", "types", "typings"] {
        match manifest.get(key) {
            Some(Value::String(target)) => targets.push(target.clone()),
            Some(Value::Object(bin)) if key == "bin" => {
                targets.extend(bin.values().filter_map(Value::as_str).map(String::from));
            }
            _ => {}
        }
    }
    let none = &Value::Null;
    let exports = manifest
        .get("exports")
        .filter(|_| !workspace.reports_subpaths);
    let exports = exports.unwrap_or(none);
    let mut exported = Vec::new();
    collect_texts(exports, &mut exported);
    exported.retain(|target| target != "./*");
    // A `*` in `exports` can stand for several directories.
    let expand = |target: String| match target.strip_suffix("/*") {
        Some(dir) => format!("{dir}/**"),
        None => target
            .replacen("/*.", "/**/*.", 1)
            .replacen("/*/", "/**/", 1),
    };
    targets.extend(exported.into_iter().map(expand));

    // `null` hides what a pattern exports, unless something else exports it too.
    let subpaths = || exports.as_object().into_iter().flatten();
    let mut hidden = Vec::new();
    for (null, _) in subpaths().filter(|(key, value)| value.is_null() && *key != ".") {
        for (pattern, target) in subpaths().filter(|(_, target)| !target.is_null()) {
            if let Some(rest) = hidden_part(null, pattern) {
                let mut found = Vec::new();
                collect_texts(target, &mut found);
                found.retain(|target| target.contains('*'));
                hidden.extend(found.iter().map(|text| expand(text.replace('*', &rest))));
            }
        }
    }
    let without_dot = |target: &str| target.trim_start_matches("./").to_string();
    hidden.retain(|target| {
        let glob = Glob::new(&without_dot(target));
        !targets
            .iter()
            .any(|other| glob.matches(&without_dot(other)))
    });
    targets.extend(hidden.iter().map(|target| format!("!{target}")));
    targets.retain(|target| !target.trim().is_empty());
    targets
}

/// What the `*` of `pattern` stands for in the subpath `null`, which can have a
/// `*` itself.
fn hidden_part(null: &str, pattern: &str) -> Option<String> {
    let (prefix, suffix) = pattern.split_once('*')?;
    let Some((head, tail)) = null.split_once('*') else {
        let rest = null.strip_prefix(prefix)?.strip_suffix(suffix)?;
        return Some(rest.to_string());
    };
    let start = head.strip_prefix(prefix)?;
    if start.is_empty() && null.len() <= pattern.len() {
        return None;
    }
    match tail.strip_suffix(suffix) {
        Some(end) => Some(format!("{start}*{end}")),
        None => suffix.ends_with(tail).then(|| format!("{start}*")),
    }
}

fn collect_texts(value: &Value, texts: &mut Vec<String>) {
    match value {
        Value::String(text) => texts.push(text.clone()),
        Value::Array(items) => items.iter().for_each(|item| collect_texts(item, texts)),
        Value::Object(map) => map.values().for_each(|item| collect_texts(item, texts)),
        _ => {}
    }
}
