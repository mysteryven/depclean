//! Finds the files of a project, and which of them are in use.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs,
    path::Path,
    sync::Mutex,
};

use ignore::{WalkBuilder, WalkState};
use rayon::iter::{
    IndexedParallelIterator, IntoParallelIterator, IntoParallelRefIterator, ParallelIterator,
};
use serde_json::{json, Value};

use crate::{
    check,
    options::Options,
    package::{self, keys},
};

use super::{
    calls::{self, Base, Pattern, Tool},
    catalog,
    compilers::Reader,
    config::{Config, Mode, Workspace, EXTENSIONS},
    cycles,
    gitignore::GitIgnore,
    glob::{escape, Glob, Globs},
    graph::{Graph, Node},
    hints::{self, Hint, Published},
    ignores::Ignores,
    imports::{self, Import, Kind, Module},
    issues::{self, Ignored, Issue, Settings, Symbol},
    lines::Position,
    manifest,
    packages::{self, Packages, Reference},
    path::{dirname, extension, is_declaration, is_in_node_modules, join, relative, to_text},
    published,
    resolve::{package_of, without_extension, Resolver, Scope, Subpath, Target, ALIASES},
    scripts,
    tools::{self, ember, web, Project},
    tsconfig::{self, SourceMap, TsConfig},
    uses::{self, declares, Dirs},
};

pub struct Report {
    pub issues: Vec<Issue>,
    /// How many files are in use.
    pub analyzed: usize,
    /// How many files the project has.
    pub total: usize,
    /// Settings, and tags of exports, that make no difference.
    pub config_hints: Vec<Hint>,
    pub tag_hints: Vec<Value>,
    /// Without this, less is known about what uses a package.
    pub is_installed: bool,
}

/// `names` has all packages, also those to ignore.
pub fn find_issues(
    root: &str,
    config: &Config,
    workspaces: &[Workspace],
    names: &[String],
    settings: &Settings,
    options: &Options,
) -> Result<Report, String> {
    let mut files = list_files(root, root, true);
    files.sort_unstable();
    let mut entries: HashSet<String> = config.file.iter().cloned().collect();
    let mut project = HashSet::new();
    let mut scopes = Vec::new();
    // Entries that have to use what they export, unlike those of a tool.
    let mut own_entries: HashSet<String> = HashSet::new();
    let mut published = Vec::new();
    let projects = tools::projects(root, workspaces, &files, config.mode.is_production());
    let read = workspaces.par_iter().zip(&projects);
    let read = read
        .map(|(workspace, project)| read_workspace(root, workspace, project, &files, config.mode));
    for (workspace, found) in workspaces.iter().zip(read.collect::<Vec<_>>()) {
        published.push(found.published);
        if !workspace.is_included {
            continue;
        }
        if workspace.has_own_entries {
            own_entries.extend(found.configured);
        }
        entries.extend(found.entries);
        project.extend(found.project);
        scopes.push(found.scope);
    }
    let mut reader = Reader::new(workspaces);
    entries.retain(|file| reader.accepts(file));
    project.retain(|file| reader.accepts(file));
    project.extend(entries.iter().cloned());

    let mut resolver = Resolver::new(scopes, &reader.extensions);
    let mut packages = Packages::new(workspaces, config.mode);
    for (index, workspace) in workspaces.iter().enumerate() {
        packages.credit_compilers(index, &workspace.compilers, &files);
    }
    let is_ignored = Ignored::new(config, workspaces);
    let mut ignores = Ignores::new(config, workspaces, settings, &is_ignored);
    let mut found = tools::run(&projects, &resolver, &mut packages, &mut ignores);
    for (dir, alias, targets) in std::mem::take(&mut found.aliases) {
        resolver.add_alias(&dir, alias, targets);
    }
    entries.retain(|file| !found.development.contains(file));
    let commands = std::mem::take(&mut found.entries);
    reader.add_pages(commands.iter());
    let started = commands.iter().cloned();
    let started: HashSet<String> = started.filter(|file| reader.accepts(file)).collect();
    entries.extend(started.iter().cloned());
    project.extend(started.iter().cloned());
    let code = scripts::CodeReader::new(root, config, workspaces, &files, &resolver, &ignores);
    let package_names = uses::Names::new(workspaces)?;
    let mut follower = Follower {
        root,
        names: &package_names,
        workspaces,
        files: &files,
        resolver: &resolver,
        reader: &reader,
        tools: calls::find_tools(workspaces),
        code,
        entries,
        project,
        started,
        packages: &mut packages,
        found: &mut found,
    };
    let (modules, subpaths, declared) = follower.follow();
    let Follower {
        entries,
        project,
        mut started,
        ..
    } = follower;
    started.extend(config.file.clone());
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

    let seen = modules.keys().chain(unused.iter().copied());
    let seen: Vec<String> = seen
        .filter_map(|file| relative(root, file).map(String::from))
        .collect();
    let mut issues: Vec<Issue> = Vec::new();
    let mut cycle_hints = Vec::new();
    let mut tag_hints = Vec::new();
    if settings.kinds.contains("files") {
        let unused = unused.into_iter();
        let unused = unused
            .filter(|file| !found.development.contains(*file) && !found.referenced.contains(*file));
        let unused = unused.filter_map(|file| relative(root, file));
        issues.extend(unused.map(|file| Issue {
            workspace: None,
            kind: "files",
            file: file.to_string(),
            symbol: file.to_string(),
            parent: None,
            symbol_kind: "unknown",
            position: Position::default(),
            symbols: Vec::new(),
        }));
    }
    let mut deepest: Vec<&Workspace> = workspaces
        .iter()
        .filter(|workspace| workspace.is_included)
        .collect();
    deepest.sort_by_key(|workspace| std::cmp::Reverse(workspace.dir.len()));
    if settings.has("unresolved") {
        issues.extend(find_unresolved(
            root,
            &packages,
            &modules,
            settings,
            &ignores,
            &resolver.git,
        ));
    }
    if settings.has("cycles") {
        let (found, unused) = find_cycles(root, config, &modules, &is_ignored);
        issues.extend(found);
        cycle_hints = unused;
    }
    let mut known = HashSet::new();
    if settings.has("unlisted") {
        let unlisted = found.issues.iter().filter(|issue| issue.kind == "unlisted");
        known.extend(unlisted.map(|issue| (issue.file.clone(), issue.symbol.clone())));
    }
    let from_tools = found.issues.into_iter();
    let from_tools: Vec<Issue> = from_tools
        .filter(|issue| settings.has(issue.kind))
        .collect();
    let mut unlisted_types = Vec::new();
    if settings.needs_packages() {
        unlisted_types = find_published(root, workspaces, &mut packages, &ignores);
        let mut finder = PackageFinder {
            root,
            config,
            settings,
            ignores: &ignores,
            packages: &mut packages,
            issues: Vec::new(),
            imported: HashSet::new(),
            incomplete: HashSet::new(),
        };
        let used: HashSet<&str> = modules.keys().map(String::as_str).collect();
        // The other half makes more of code that is invalid.
        let mut seen = uses::Seen {
            names: &package_names,
            done: HashSet::new(),
            named: HashMap::new(),
        };
        for (path, followed) in &modules {
            if project.contains(path) || resolver.git.is_ignored(path) {
                finder.read(path, followed, &|_| true, true);
                seen.done.extend(followed.is_valid.then_some(path.as_str()));
                seen.named.insert(path, followed.named.clone());
            }
        }
        let dirs = Dirs::new(root, &files, workspaces);
        let is_production = config.mode.is_production();
        let reports_files = settings.has("files");
        if !is_production && !reports_files {
            // Not every way to start a file is known, so all of them count,
            // unless the report says that they are unused.
            let others = project
                .par_iter()
                .filter(|file| !modules.contains_key(*file));
            let others =
                others.map(|file| (file, read_file(file, &resolver, &reader, &package_names)));
            for (path, followed) in others.collect::<BTreeMap<_, _>>() {
                let nested = dirs.nested(path);
                let is_counted = |name: &str| !nested.is_some_and(|own| declares(own, name));
                finder.read(path, &followed, &is_counted, nested.is_none());
                seen.done.extend(followed.is_valid.then_some(path.as_str()));
                seen.named.insert(path, followed.named);
            }
        }
        // What makes the missing code can take it from other workspaces.
        for workspace in &finder.incomplete {
            let packages = &mut finder.packages;
            packages.credit_dependencies(*workspace, &finder.imported);
        }
        let scope = match (is_production, reports_files) {
            (true, _) => uses::Scope::Production(&used),
            (false, true) => uses::Scope::Used(&used),
            (false, false) => uses::Scope::All,
        };
        uses::find(root, &files, &dirs, &scope, &seen, options, finder.packages)?;
        let found = finder.finish(workspaces, options)?;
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
        let found = catalog::find_issues(root, workspaces, found.catalogs).into_iter();
        issues.extend(found.filter(|issue| settings.has(issue.kind)));
    }
    if settings.needs_exports() {
        let paths: Vec<String> = modules.keys().cloned().collect();
        let graph = connect(modules, &entries, &started, &declared);
        let found = paths.par_iter().enumerate().filter_map(|(index, path)| {
            let mut workspaces = deepest.iter();
            let workspace = workspaces.find(|workspace| relative(&workspace.dir, path).is_some());
            let file = relative(root, path);
            workspace.zip(file).map(|(workspace, file)| {
                issues::find_in_file(&graph, index, file, workspace, settings)
            })
        });
        for (found, tags) in found.collect::<Vec<_>>() {
            issues.extend(found);
            tag_hints.extend(tags);
        }
    }
    // Imports can lead to files that aren't part of the project.
    issues
        .retain(|issue| !reader.accepts(&issue.file) || project.contains(&join(root, &issue.file)));
    // In production a configuration file isn't, but what it names has to be there.
    issues.extend(from_tools);
    issues.retain(|issue| {
        let is_same = |other: &Issue| (&other.file, &other.symbol) == (&issue.file, &issue.symbol);
        !(issue.kind == "unlisted" && unlisted_types.iter().any(is_same))
    });
    // What a package publishes doesn't have to be part of it either.
    issues.extend(
        unlisted_types
            .into_iter()
            .filter(|issue| settings.has(issue.kind)),
    );
    issues.retain(|issue| !is_ignored.has(issue.kind, &issue.file));
    issues.sort_by(|a, b| (&a.file, a.position).cmp(&(&b.file, b.position)));
    let checked = hints::Project {
        root,
        config,
        workspaces,
        names,
        settings,
        files: &files,
        seen: &seen,
        published: &published,
        started: &commands,
    };
    Ok(Report {
        issues,
        analyzed,
        total,
        config_hints: checked.find_hints(&is_ignored, &ignores, cycle_hints),
        tag_hints,
        is_installed: packages.is_any_installed(),
    })
}

/// Finds unlisted dependencies that the published types need.
fn find_published(
    root: &str,
    workspaces: &[Workspace],
    packages: &mut Packages,
    ignores: &Ignores,
) -> Vec<Issue> {
    let needed = workspaces.par_iter().enumerate();
    let needed = needed.filter(|(_, workspace)| workspace.is_included);
    let needed = needed.map(|(index, workspace)| (index, published::find(workspace)));
    let mut seen = HashSet::new();
    let mut issues = Vec::new();
    for (workspace, needed) in needed.collect::<Vec<_>>() {
        for package in needed {
            let reference = Reference {
                name: &package.name,
                is_type_only: true,
                is_installed: package.is_installed,
                is_published: true,
                is_development: false,
                is_caught: false,
            };
            let is_listed = packages.credit(workspace, reference);
            let file = relative(root, &package.file).unwrap_or(&package.file);
            if is_listed || ignores.has("unlisted", file, workspace, &package.name) {
                continue;
            }
            if seen.insert((file.to_string(), package.name.clone())) {
                issues.push(packages::unlisted(file, &package.name, package.position));
            }
        }
    }
    issues
}

/// Finds unused, unlisted and optional dependencies.
struct PackageFinder<'f, 'w> {
    root: &'f str,
    config: &'f Config,
    settings: &'f Settings,
    ignores: &'f Ignores<'f>,
    packages: &'f mut Packages<'w>,
    issues: Vec<Issue>,
    /// The packages that any code imports.
    imported: HashSet<String>,
    /// The workspaces with imports of code that isn't there.
    incomplete: HashSet<usize>,
}

impl PackageFinder<'_, '_> {
    /// Records the packages that a file uses.
    fn read(
        &mut self,
        path: &str,
        followed: &Followed,
        is_counted: &dyn Fn(&str) -> bool,
        is_reported: bool,
    ) {
        let Some((workspace, file)) = self.packages.owner(path).zip(relative(self.root, path))
        else {
            return;
        };
        let imports = &followed.module.imports;
        let imported = followed.packages.iter();
        self.imported
            .extend(imported.map(|package| package.name.clone()));
        let mut missing = followed.missing.iter().map(|index| &imports[*index]);
        if missing.any(|import| is_own_code(&import.specifier)) {
            self.incomplete.insert(workspace);
        }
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
            if let Some(name) = name.filter(|name| self.packages.is_known(workspace, name)) {
                references.push((name, false, true, import, import.first));
            }
        }
        let is_strict = self.config.mode.is_strict();
        let mut seen = HashSet::new();
        for (name, is_external, is_installed, import, position) in references {
            if !is_counted(name) {
                continue;
            }
            let is_listed = self.packages.credit(
                workspace,
                Reference {
                    name,
                    is_type_only: import.is_type_only,
                    is_installed,
                    is_published: false,
                    is_development: is_external && import.is_type_only && is_strict,
                    is_caught: import.is_caught,
                },
            );
            let is_tagged = !import.tags.is_empty() && self.settings.is_ignored(&import.tags);
            if is_reported
                && !is_listed
                && !is_tagged
                && !self.ignores.has("unlisted", file, workspace, name)
                && seen.insert(name)
            {
                self.issues.push(packages::unlisted(file, name, position));
            }
        }
    }

    fn finish(mut self, workspaces: &[Workspace], options: &Options) -> Result<Vec<Issue>, String> {
        let Self {
            root,
            packages,
            ignores,
            ..
        } = self;
        let found = packages.find_issues(root).into_iter();
        self.issues.extend(found.filter(|issue| {
            let workspace = packages.owner(&join(root, &issue.file));
            !workspace.is_some_and(|workspace| {
                // TypeScript isn't needed twice either.
                let is_repeated = issue.kind == "devDependencies"
                    && matches!(issue.symbol.as_str(), "knip" | "typescript")
                    && keys(&workspaces[workspace].manifest, "dependencies")
                        .contains(&issue.symbol);
                !is_repeated && ignores.has(issue.kind, &issue.file, workspace, &issue.symbol)
            })
        }));
        let ignored = check::Ignored::new(options)?;
        let installed = package::Packages::default();
        self.issues.retain(|issue| {
            let is_missing = issue.kind == "unlisted";
            !(is_missing && options.skip_missing
                || ignored.has(&issue.symbol, &installed, Path::new(root)))
        });
        Ok(self.issues)
    }
}

/// Finds subpaths of `imports` and `exports` that nothing uses.
fn find_subpaths(root: &str, workspaces: &[Workspace], used: &UsedSubpaths) -> Vec<Issue> {
    let mut issues = Vec::new();
    for workspace in workspaces.iter().filter(|workspace| workspace.is_included) {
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
                workspace: None,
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
    packages: &Packages,
    modules: &BTreeMap<String, Followed>,
    settings: &Settings,
    ignores: &Ignores,
    git: &GitIgnore,
) -> Vec<Issue> {
    let mut issues = Vec::new();
    for (path, followed) in modules
        .iter()
        .filter(|(_, followed)| !followed.missing.is_empty())
    {
        let Some((workspace, file)) = packages.owner(path).zip(relative(root, path)) else {
            continue;
        };
        let mut seen = HashSet::new();
        for import in followed
            .missing
            .iter()
            .map(|index| &followed.module.imports[*index])
        {
            let specifier = &import.specifier;
            if !import.tags.is_empty() && settings.is_ignored(&import.tags)
                || !seen.insert(specifier)
                || is_generated(path, specifier, git)
                || ignores.has("unresolved", file, workspace, specifier)
            {
                continue;
            }
            issues.push(Issue {
                workspace: None,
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

/// Whether the specifier is for code of the project.
fn is_own_code(specifier: &str) -> bool {
    let extension = extension(specifier);
    specifier.starts_with('.') && (extension.is_empty() || EXTENSIONS.contains(&extension))
}

/// Whether Git ignores the missing file, so something makes it.
fn is_generated(file: &str, specifier: &str, git: &GitIgnore) -> bool {
    let path = join(dirname(file), specifier);
    let extension = extension(specifier);
    let others = ALIASES.iter().find(|(name, _)| *name == extension);
    let base = path.strip_suffix(extension).unwrap_or(&path);
    let mut others = others.into_iter().flat_map(|(_, others)| *others);
    git.is_ignored(&path) || others.any(|other| git.is_ignored(&format!("{base}{other}")))
}

/// Finds files that import each other, and allowed cycles that don't exist.
fn find_cycles(
    root: &str,
    config: &Config,
    modules: &BTreeMap<String, Followed>,
    is_ignored: &Ignored,
) -> (Vec<Issue>, Vec<Hint>) {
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
    let mut allowed: Vec<(Vec<&str>, String)> = allowed
        .filter_map(|path| {
            let mut path: Vec<&str> = path.as_array()?.iter().filter_map(Value::as_str).collect();
            let given = path.join(" → ");
            if path.len() > 1 && path.first() == path.last() {
                path.pop();
            }
            let first = (0..path.len()).min_by_key(|index| path[*index])?;
            path.rotate_left(first);
            Some((path, given))
        })
        .collect();

    let name = |file: usize| relative(root, paths[file]).unwrap_or(paths[file]);
    let found = cycles::find(&successors)
        .into_iter()
        .filter_map(|mut cycle| {
            let names: Vec<&str> = cycle.iter().map(|file| name(*file)).collect();
            let count = allowed.len();
            allowed.retain(|(path, _)| *path != names);
            if allowed.len() < count {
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
                workspace: None,
                kind: "cycles",
                file: name(cycle[0]).to_string(),
                symbol: names.join(" → "),
                parent: None,
                symbol_kind: "unknown",
                position: Position::default(),
                symbols: symbols.collect(),
            })
        });
    let found = found.collect();
    // Those with the same files are together.
    let mut unused: Vec<Hint> = Vec::new();
    while let Some((first, _)) = allowed.first().cloned() {
        let (same, others) = allowed.into_iter().partition(|(path, _)| *path == first);
        allowed = others;
        let same: Vec<(Vec<&str>, String)> = same;
        let same = same.into_iter();
        unused.extend(same.map(|(_, path)| json!({ "type": "cycles.allow", "identifier": path })));
    }
    (found, unused)
}

struct UsedPackage {
    import: usize,
    name: String,
    is_installed: bool,
}

/// A module, and the file that each of its imports resolves to.
struct Followed {
    is_valid: bool,
    /// The packages that it names, also in other ways than imports.
    named: Vec<usize>,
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
    declared: &Declared,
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
        let codes = declared.get(&path).into_iter().flatten();
        Node {
            declares: codes.filter_map(|code| index.get(code).copied()).collect(),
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
    published: Published,
}

fn read_workspace(
    root: &str,
    workspace: &Workspace,
    tools: &Project,
    files: &[String],
    mode: Mode,
) -> Found {
    let mut tsconfig = tsconfig::read(&workspace.dir).unwrap_or_default();
    tsconfig.source_maps.extend(ember::source_map(tools));
    tsconfig.source_maps.extend(web::svelte_source_maps(tools));
    let entry = workspace.entry_globs(mode);
    let targets = manifest_targets(workspace);
    let (published, missing) =
        manifest_entries(root, workspace, &targets, &tsconfig.source_maps, files);
    let published = Globs::new(published);
    let declared = declarations(root, &tsconfig);
    let project =
        workspace.project_globs(mode, &tools.project_patterns(), &tools.config_patterns());

    let to_paths = |found: Vec<&String>| -> Vec<String> {
        let found = found.into_iter();
        found.map(|file| join(root, file)).collect()
    };
    let configured = to_paths(entry.find(files));
    let mut declarations = declared.find(files);
    declarations.retain(|file| is_declaration(file));
    // Shared declarations can be links to files of the project.
    let linked = tsconfig
        .files
        .iter()
        .filter(|file| is_in_node_modules(file) && is_declaration(file));
    let linked = linked.filter_map(|file| Some(to_text(&fs::canonicalize(file).ok()?)));
    let linked = linked.filter(|file| !is_in_node_modules(file) && relative(root, file).is_some());
    let mut entries = configured.clone();
    entries.extend(to_paths(published.find(files)));
    entries.extend(to_paths(declarations));
    entries.extend(linked);
    if !workspace.has_default_entries() {
        entries.extend(find_ignored(root, &entry));
    }
    let mut paths = tsconfig::resolve_paths(&workspace.paths, &workspace.dir);
    paths.extend(tsconfig.paths);
    let get = |key: &str| workspace.manifest.get(key);
    Found {
        entries,
        configured: match workspace.has_own_entries {
            true => configured,
            false => Vec::new(),
        },
        project: to_paths(project.find(files)),
        scope: Scope {
            dir: workspace.dir.clone(),
            package: Some(workspace.package_name()),
            aliases: aliases_of(&workspace.manifest),
            exports: get("exports").cloned().unwrap_or_default(),
            imports: get("imports").cloned().unwrap_or_default(),
            paths,
            root_dirs: tsconfig.root_dirs,
            source_maps: tsconfig.source_maps,
        },
        published: Published {
            entries: published,
            declarations: declared,
            missing,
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

/// Finds entry files that Git ignores: naming them in the configuration is enough.
fn find_ignored(root: &str, entry: &Globs) -> Vec<String> {
    let bases: BTreeSet<&str> = entry.bases().collect();
    let is_covered = |base: &str| {
        let mut others = bases.iter().filter(|other| **other != base);
        others.any(|other| other.is_empty() || relative(other, base).is_some())
    };
    let wanted = bases.iter().filter(|base| !is_covered(base));
    let files = wanted.flat_map(|base| list_files(root, &join(root, base), false));
    let files = files.filter(|file| entry.matches(file));
    files.map(|file| join(root, &file)).collect()
}

/// The directory of a package, and a key in its `exports` or `imports`.
type UsedSubpaths = HashSet<(String, String)>;

/// Declaration files of subpaths, with the files that imports of them lead to.
type Declared = HashMap<String, BTreeSet<String>>;

/// Reads a file, and finds what its imports lead to.
fn read_file(file: &str, resolver: &Resolver, reader: &Reader, names: &uses::Names) -> Followed {
    let source = fs::read(file).unwrap_or_default();
    let module = reader.read(file, &String::from_utf8_lossy(&source));
    let is_valid = module.is_some();
    let module = module.unwrap_or_default();
    let mut missing = Vec::new();
    let mut packages = Vec::new();
    let mut files = Vec::new();
    let imports = module.imports.iter().enumerate();
    let targets = imports.map(|(index, import)| {
        match resolver.resolve(&import.specifier, file) {
            Target::File(path) => {
                files.push(index);
                return reader.accepts(&path).then_some(path);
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
                if (is_installed || !import.is_optional) && import.kind != Kind::Augment =>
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
    Followed {
        is_valid,
        named: names.find(&source),
        module,
        targets,
        missing,
        files,
        packages,
    }
}

/// Follows what files use to other files.
struct Follower<'r, 'w> {
    root: &'r str,
    workspaces: &'r [Workspace],
    files: &'r [String],
    resolver: &'r Resolver,
    reader: &'r Reader<'r>,
    names: &'r uses::Names,
    tools: HashSet<Tool>,
    code: scripts::CodeReader<'r>,
    entries: HashSet<String>,
    project: HashSet<String>,
    /// Entries that aren't in the configuration, but something runs or loads.
    started: HashSet<String>,
    packages: &'r mut Packages<'w>,
    found: &'r mut tools::Found,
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
        let mut entries = match scripts.is_empty() {
            true => Vec::new(),
            false => self.code.read(file, &scripts, self.packages, self.found),
        };
        let mut found = Vec::new();
        let patterns = calls.patterns.iter();
        for pattern in patterns.filter(|pattern| self.tools.contains(&pattern.tool)) {
            let files = self.expand(file, pattern);
            match pattern.is_text {
                true => found.extend(files),
                false => entries.extend(files),
            }
        }
        let is_wanted = |file: &String| self.reader.accepts(file) && !is_in_node_modules(file);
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
        let files = globs.find(self.files).into_iter();
        let files = files.map(|file| join(self.root, file));
        let files = files.filter(|file| match (&pattern.filter, relative(&base, file)) {
            (Some(filter), Some(path)) => filter.is_match(&format!("./{path}")),
            _ => true,
        });
        files.collect()
    }

    /// Files that `package.json` has for a subpath are entry files once it's used.
    /// Returns the new ones. `target` is what the import leads to.
    fn claim(
        &mut self,
        subpath: Subpath,
        target: Option<&String>,
        subpaths: &mut UsedSubpaths,
        declared: &mut Declared,
    ) -> Vec<String> {
        let mut added = Vec::new();
        for file in subpath.files {
            let code = target.filter(|target| **target != file);
            if let Some(code) = code.filter(|_| is_declaration(&file)) {
                let codes = declared.entry(file.clone()).or_default();
                codes.insert(code.clone());
            }
            let is_wanted = self.reader.accepts(&file)
                && !is_in_node_modules(&file)
                && !self.entries.contains(&file);
            if is_wanted && !self.resolver.git.is_ignored(&file) {
                self.project.insert(file.clone());
                self.entries.insert(file.clone());
                added.push(file);
            }
        }
        subpaths.insert((subpath.dir, subpath.key));
        added
    }

    /// Follows the imports, one level at a time.
    fn follow(&mut self) -> (BTreeMap<String, Followed>, UsedSubpaths, Declared) {
        let Self {
            resolver,
            reader,
            names,
            ..
        } = *self;
        let mut subpaths = UsedSubpaths::new();
        let mut declared = Declared::new();
        for (specifier, file) in std::mem::take(&mut self.found.specifiers) {
            if let Some(subpath) = resolver.subpath(&specifier, &file, None) {
                self.claim(subpath, None, &mut subpaths, &mut declared);
            }
        }
        // The same import in the same directory is about the same subpath.
        let mut seen_specifiers = HashSet::new();
        let mut seen = self.entries.clone();
        let mut modules = BTreeMap::new();
        let mut level: Vec<String> = self.entries.iter().cloned().collect();
        while !level.is_empty() {
            let found = level.into_par_iter().map(|file| {
                let followed = read_file(&file, resolver, reader, names);
                (file, followed)
            });
            level = Vec::new();
            for (file, followed) in found.collect::<Vec<_>>() {
                for (import, target) in followed.module.imports.iter().zip(&followed.targets) {
                    let key = (dirname(&file).to_string(), import.specifier.clone());
                    let is_relative = import.specifier.starts_with('.');
                    if !is_relative && seen_specifiers.insert(key) {
                        let found = resolver.subpath(&import.specifier, &file, target.as_deref());
                        let files = found.map(|subpath| {
                            self.claim(subpath, target.as_ref(), &mut subpaths, &mut declared)
                        });
                        let files = files.into_iter().flatten();
                        level.extend(files.filter(|file| seen.insert(file.clone())));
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
        (modules, subpaths, declared)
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

/// The files in a directory, relative to the root.
fn list_files(root: &str, dir: &str, respects_git: bool) -> Vec<String> {
    let git = GitIgnore::default();
    let walk = WalkBuilder::new(dir)
        .standard_filters(false)
        .filter_entry(move |entry| {
            let name = entry.file_name();
            let is_dir = entry.file_type().is_some_and(|kind| kind.is_dir());
            // A directory that was asked for counts, even if Git ignores it.
            let is_start = entry.depth() == 0;
            let is_left_out = || respects_git && git.is_named(entry.path(), is_dir);
            name != "node_modules" && name != ".git" && (is_start || !is_left_out())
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

/// Patterns for what `package.json` publishes, and what of that doesn't exist. Output
/// stands for its source.
fn manifest_entries(
    root: &str,
    workspace: &Workspace,
    targets: &[String],
    maps: &[SourceMap],
    files: &[String],
) -> (Vec<String>, Vec<String>) {
    let dir = &workspace.dir;
    let extensions = workspace.compilers.extensions();
    let extensions: Vec<&str> = extensions.map(|name| &name[1..]).collect();
    let extensions = extensions.join(",");
    let has_file = |pattern: &str| {
        let glob = Glob::new(pattern);
        files.iter().any(|file| glob.matches(file))
    };
    let git = GitIgnore::default();
    let mut missing: Vec<String> = Vec::new();
    let patterns = targets.iter().filter_map(|target| {
        let mark = if target.starts_with('!') { "!" } else { "" };
        let target = &target[mark.len()..];
        let literal = join(dir, target.trim_start_matches('/'));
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
        let existing = sources.iter().find(|source| has_file(source));
        let source = existing.or(sources.first()).cloned();
        let is_found = existing.is_some()
            || match target.contains('*') {
                true => relative(root, &path).is_some_and(has_file),
                false => Path::new(&literal).exists(),
            };
        let is_package = || {
            let name = package_of(target).filter(|_| !target.starts_with('/'));
            name.is_some_and(|name| is_dependency(&workspace.manifest, name))
        };
        if !is_found && mark.is_empty() && !git.is_ignored(&literal) && !is_package() {
            missing.push(target.to_string());
        }
        let pattern = source.or_else(|| relative(root, &path).map(String::from))?;
        Some(format!("{mark}{pattern}"))
    });
    let patterns = patterns.collect();
    (patterns, missing)
}

fn is_dependency(manifest: &Value, name: &str) -> bool {
    let kinds = [
        "dependencies",
        "devDependencies",
        "peerDependencies",
        "optionalDependencies",
    ];
    let mut kinds = kinds.iter().filter_map(|kind| manifest.get(kind));
    kinds.any(|listed| listed.get(name).is_some())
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
