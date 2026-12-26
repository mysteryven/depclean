//! Finds the files of a project, and which of them are in use.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
};

use rayon::iter::{IndexedParallelIterator, IntoParallelRefIterator, ParallelIterator};
use serde_json::{json, Value};

use crate::options::Options;

use super::{
    calls::{self},
    catalog,
    compilers::Reader,
    config::{Config, Workspace, EXTENSIONS},
    cycles,
    dependencies::{self, find_published},
    entries::{self, collect_texts, list_files, Start},
    follow::{is_ambient, Declared, Followed, Follower, UsedSubpaths},
    gitignore::GitIgnore,
    graph::{Graph, Node},
    hints::{self, Hint},
    ignores::Ignores,
    imports::{Import, Kind},
    issues::{self, Ignored, Issue, Settings, Symbol},
    lines::Position,
    manifest,
    packages::Packages,
    path::{dirname, extension, join, relative},
    resolve::{Resolver, ALIASES},
    scripts,
    tools::{self},
    uses::{self},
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
    let projects = tools::projects(root, workspaces, &files, config.mode.is_production());
    let Start {
        mut entries,
        own_entries,
        mut project,
        scopes,
        published,
    } = entries::find(root, config, workspaces, &projects, &files);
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
        let is_used =
            |file: &String| found.development.contains(file) || found.referenced.contains(file);
        let unused = unused.into_iter().filter(|file| !is_used(file));
        issues.extend(unused.filter_map(|file| Some(unused_file(relative(root, file)?))));
    }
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
        let check = dependencies::Check {
            root,
            files: &files,
            workspaces,
            config,
            settings,
            options,
            ignores: &ignores,
            resolver: &resolver,
            reader: &reader,
            names: &package_names,
            modules: &modules,
            project: &project,
        };
        let found = check.find_issues(&mut packages)?;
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
        let (found, tags) = find_unused_exports(root, workspaces, &graph, &paths, settings);
        issues.extend(found);
        tag_hints = tags;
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

/// Finds exports that nothing uses, and tags that make no difference.
fn find_unused_exports(
    root: &str,
    workspaces: &[Workspace],
    graph: &Graph,
    paths: &[String],
    settings: &Settings,
) -> (Vec<Issue>, Vec<Value>) {
    let included = workspaces.iter().filter(|workspace| workspace.is_included);
    let mut deepest: Vec<&Workspace> = included.collect();
    deepest.sort_by_key(|workspace| std::cmp::Reverse(workspace.dir.len()));
    let found = paths.par_iter().enumerate().filter_map(|(index, path)| {
        let mut workspaces = deepest.iter();
        let workspace = workspaces.find(|workspace| relative(&workspace.dir, path).is_some())?;
        let file = relative(root, path)?;
        Some(issues::find_in_file(
            graph, index, file, workspace, settings,
        ))
    });
    let (issues, tags): (Vec<_>, Vec<_>) = found.collect::<Vec<_>>().into_iter().unzip();
    let tags = tags.into_iter().flatten();
    (issues.into_iter().flatten().collect(), tags.collect())
}

fn unused_file(file: &str) -> Issue {
    Issue {
        workspace: None,
        kind: "files",
        file: file.to_string(),
        symbol: file.to_string(),
        parent: None,
        symbol_kind: "unknown",
        position: Position::default(),
        symbols: Vec::new(),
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
pub fn is_own_code(specifier: &str) -> bool {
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
