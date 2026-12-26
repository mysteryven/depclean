//! Lists the files of a project, and finds the ones that it starts with.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fs,
    path::Path,
    sync::Mutex,
};

use ignore::{WalkBuilder, WalkState};
use rayon::iter::{IndexedParallelIterator, IntoParallelRefIterator, ParallelIterator};
use serde_json::Value;

use super::{
    config::{Config, Mode, Workspace},
    gitignore::GitIgnore,
    glob::{escape, Glob, Globs},
    hints::Published,
    path::{is_declaration, is_in_node_modules, join, relative, to_text},
    resolve::{package_of, without_extension, Scope},
    tools::{ember, web, Project},
    tsconfig::{self, SourceMap, TsConfig},
};

/// Where to start, for all workspaces.
pub struct Start {
    pub entries: HashSet<String>,
    /// Entries that have to use what they export, unlike those of a tool.
    pub own_entries: HashSet<String>,
    pub project: HashSet<String>,
    pub scopes: Vec<Scope>,
    pub published: Vec<Published>,
}

pub fn find(
    root: &str,
    config: &Config,
    workspaces: &[Workspace],
    projects: &[Project],
    files: &[String],
) -> Start {
    let mut start = Start {
        entries: config.file.iter().cloned().collect(),
        own_entries: HashSet::new(),
        project: HashSet::new(),
        scopes: Vec::new(),
        published: Vec::new(),
    };
    let read = workspaces.par_iter().zip(projects);
    let read = read
        .map(|(workspace, project)| read_workspace(root, workspace, project, files, config.mode));
    for (workspace, found) in workspaces.iter().zip(read.collect::<Vec<_>>()) {
        start.published.push(found.published);
        if !workspace.is_included {
            continue;
        }
        if workspace.has_own_entries {
            start.own_entries.extend(found.configured);
        }
        start.entries.extend(found.entries);
        start.project.extend(found.project);
        start.scopes.push(found.scope);
    }
    start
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

/// The files in a directory, relative to the root.
pub fn list_files(root: &str, dir: &str, respects_git: bool) -> Vec<String> {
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
            let name = package_of(target).filter(|_| !crate::path::is_absolute(target));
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

pub fn collect_texts(value: &Value, texts: &mut Vec<String>) {
    match value {
        Value::String(text) => texts.push(text.clone()),
        Value::Array(items) => items.iter().for_each(|item| collect_texts(item, texts)),
        Value::Object(map) => map.values().for_each(|item| collect_texts(item, texts)),
        _ => {}
    }
}
