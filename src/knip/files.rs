//! Finds the files of a project, and which of them are in use.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    sync::Mutex,
};

use ignore::{WalkBuilder, WalkState};
use rayon::iter::{
    IndexedParallelIterator, IntoParallelIterator, IntoParallelRefIterator, ParallelIterator,
};
use serde_json::Value;

use super::{
    config::{Config, Workspace, EXTENSIONS},
    exports::Position,
    glob::{escape, Glob, Globs},
    graph::{Graph, Node},
    imports::{self, Module},
    issues::{self, Ignored, Issue, Settings},
    path::{extension, is_declaration, join, relative, to_text},
    resolve::{without_extension, Resolver, Scope},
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
    let read = workspaces.par_iter();
    let read = read.map(|workspace| read_workspace(root, workspace, &files));
    for found in read.collect::<Vec<_>>() {
        entries.extend(found.entries);
        project.extend(found.project);
        scopes.push(found.scope);
    }
    let is_accepted = |file: &String| EXTENSIONS.contains(&extension(file));
    entries.retain(is_accepted);
    project.retain(is_accepted);
    project.extend(entries.iter().cloned());

    let resolver = Resolver::new(scopes);
    let modules = follow(&mut entries, &mut project, &resolver);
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
        let unused = unused.into_iter().filter_map(|file| relative(root, file));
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
    if settings.needs_exports() {
        let mut deepest: Vec<&Workspace> = workspaces.iter().collect();
        deepest.sort_by_key(|workspace| std::cmp::Reverse(workspace.dir.len()));
        let paths: Vec<String> = modules.keys().cloned().collect();
        let graph = connect(modules, &entries);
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
    issues.retain(|issue| !is_ignored.has(issue.kind, &issue.file));
    issues.sort_by(|a, b| (&a.file, a.position).cmp(&(&b.file, b.position)));
    Report {
        issues,
        analyzed,
        total,
    }
}

/// A module, and the file that each of its imports resolves to.
struct Followed {
    module: Module,
    targets: Vec<Option<String>>,
}

fn connect(modules: BTreeMap<String, Followed>, entries: &HashSet<String>) -> Graph {
    let index: HashMap<String, usize> = modules.keys().cloned().zip(0..).collect();
    let mut links = Vec::new();
    let nodes = modules.into_iter().map(|(path, mut followed)| {
        let imports = std::mem::take(&mut followed.module.imports);
        let imports = imports.into_iter().zip(followed.targets);
        links.push(imports.filter_map(|(import, target)| Some((index[&target?], import.uses))));
        Node {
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
    project: Vec<String>,
    scope: Scope,
}

fn read_workspace(root: &str, workspace: &Workspace, files: &[String]) -> Found {
    let tsconfig = tsconfig::read(&workspace.dir).unwrap_or_default();
    let entry = workspace.globs(without_production_exclusions(&workspace.entry));
    let published = Globs::new(manifest_entries(
        root,
        workspace,
        &tsconfig.source_maps,
        files,
    ));
    let declared = declarations(root, &tsconfig);
    let project = workspace.globs(without_production_exclusions(&workspace.project));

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
        project: find(&|file| project.matches(file)),
        scope: Scope {
            dir: workspace.dir.clone(),
            package: get("name").and_then(Value::as_str).map(String::from),
            exports: get("exports").cloned().unwrap_or_default(),
            imports: get("imports").cloned().unwrap_or_default(),
            paths,
            source_maps: tsconfig.source_maps,
        },
    }
}

/// Follows the imports, one level at a time.
fn follow(
    entries: &mut HashSet<String>,
    project: &mut HashSet<String>,
    resolver: &Resolver,
) -> BTreeMap<String, Followed> {
    let mut seen = entries.clone();
    let mut modules = BTreeMap::new();
    let mut level: Vec<String> = entries.iter().cloned().collect();
    while !level.is_empty() {
        let found = level.into_par_iter().map(|file| {
            let source = fs::read(&file).unwrap_or_default();
            let module = imports::find(&file, &String::from_utf8_lossy(&source));
            let module = module.unwrap_or_default();
            let targets = module.imports.iter().map(|import| {
                let path = resolver.resolve(&import.specifier, &file)?;
                EXTENSIONS.contains(&extension(&path)).then_some(path)
            });
            let targets = targets.collect();
            (file, Followed { module, targets })
        });
        level = Vec::new();
        for (file, followed) in found.collect::<Vec<_>>() {
            for (import, target) in followed.module.imports.iter().zip(&followed.targets) {
                let Some(target) = target else {
                    continue;
                };
                if import.kind == imports::Kind::Entry {
                    project.insert(target.clone());
                    entries.insert(target.clone());
                }
                if seen.insert(target.clone()) {
                    level.push(target.clone());
                }
            }
            modules.insert(file, followed);
        }
    }
    modules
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

/// Excluding a pattern with a `!` at the end is only for production.
fn without_production_exclusions(patterns: &[String]) -> impl Iterator<Item = &String> {
    let mut patterns = patterns.iter();
    std::iter::from_fn(move || {
        patterns.find(|pattern| !(pattern.starts_with('!') && pattern.ends_with('!')))
    })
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
