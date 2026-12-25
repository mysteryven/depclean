//! Packages that the types a package publishes need. Whoever installs it needs
//! them too, so they can't be development dependencies.

use std::{collections::HashSet, fs, path::Path};

use oxc_resolver::{ResolveOptions, Resolver};
use serde_json::{Map, Value};

use super::{
    config::{Workspace, EXTENSIONS},
    glob::{escape, Globs},
    imports::{self, Kind},
    lines::Position,
    packages::types_for,
    path::{is_declaration, join, relative, to_text},
    resolve::{clean, find_export, has_protocol, is_package, package_of},
};
use crate::package::{is_core_module, keys, read_json};

pub struct Dependency {
    /// The declaration file that needs it.
    pub file: String,
    pub name: String,
    pub position: Position,
    pub is_installed: bool,
}

/// Resolves to types first, like TypeScript does.
fn create_resolver() -> Resolver {
    let aliases = [
        (".ts", ".d.ts", ".ts"),
        (".mts", ".d.mts", ".mts"),
        (".cts", ".d.cts", ".cts"),
        (".js", ".d.ts", ".js"),
        (".mjs", ".d.mts", ".mjs"),
        (".cjs", ".d.cts", ".cjs"),
    ];
    let extensions = [".d.ts", ".d.mts", ".d.cts"].iter().chain(EXTENSIONS);
    let conditions = ["types", "import", "require", "node", "default"];
    Resolver::new(ResolveOptions {
        extensions: extensions.map(ToString::to_string).collect(),
        extension_alias: aliases
            .iter()
            .map(|(name, types, code)| {
                let others = [types, code].map(ToString::to_string);
                (name.to_string(), others.to_vec())
            })
            .collect(),
        condition_names: conditions.map(String::from).to_vec(),
        node_path: false,
        ..ResolveOptions::default()
    })
}

/// Finds what the declarations of a workspace need.
pub fn find(workspace: &Workspace) -> Vec<Dependency> {
    let none = Map::new();
    let manifest = workspace.manifest.as_object().unwrap_or(&none);
    let is_set = |value: &Value| !matches!(value, Value::Null | Value::Bool(false));
    let config = manifest.get("publishConfig").and_then(Value::as_object);
    if manifest.get("private").is_some_and(is_set)
        || config.is_some_and(|config| config.get("directory").is_some_and(is_set))
    {
        return Vec::new();
    }
    let get = |key: &str| {
        let published = config.and_then(|config| config.get(key));
        published.or_else(|| manifest.get(key))
    };
    let mut files = find_entries(&workspace.dir, &get);
    if files.is_empty() {
        return Vec::new();
    }

    let resolver = create_resolver();
    let mut seen: HashSet<String> = files.iter().cloned().collect();
    let mut found = Vec::new();
    while let Some(file) = files.pop() {
        let source = fs::read_to_string(&file).unwrap_or_default();
        let module = imports::find(&file, &source).unwrap_or_default();
        for import in module.imports {
            let specifier = clean(&import.specifier);
            // `icons:home` is about the package `icons`.
            let specifier = match specifier.split_once(':') {
                Some((name, _)) if is_package(name) && !has_protocol(specifier) => name,
                _ => specifier,
            };
            if import.kind == Kind::Augment || is_core_module(specifier) {
                continue;
            }
            let name = package_of(specifier).filter(|_| is_package(specifier));
            if let Some(name) = name.filter(|name| *name != workspace.package_name()) {
                let (name, is_installed) = provider(&resolver, name, &file, &workspace.manifest);
                found.push(Dependency {
                    file: file.clone(),
                    name,
                    position: import.position,
                    is_installed,
                });
            } else if name.is_some() || specifier.starts_with('.') {
                let resolved = resolver.resolve_file(&file, specifier).ok();
                let path = resolved.and_then(|found| declaration_of(&to_text(found.path())));
                let path = path.filter(|path| relative(&workspace.dir, path).is_some());
                if let Some(path) = path.filter(|path| seen.insert(path.clone())) {
                    files.push(path);
                }
            }
        }
    }
    found
}

/// The declaration file for a file, if there is one.
fn declaration_of(path: &str) -> Option<String> {
    let declaration = to_declaration(path)?;
    (is_declaration(path) || Path::new(&declaration).is_file()).then_some(declaration)
}

fn to_declaration(target: &str) -> Option<String> {
    let extensions = [(".js", ".d.ts"), (".mjs", ".d.mts"), (".cjs", ".d.cts")];
    let mut found = extensions
        .iter()
        .filter_map(|(code, types)| Some(format!("{}{types}", target.strip_suffix(code)?)));
    found
        .next()
        .or_else(|| is_declaration(target).then(|| target.to_string()))
}

/// The package that has the types of `name`, and whether it's installed.
fn provider(resolver: &Resolver, name: &str, file: &str, manifest: &Value) -> (String, bool) {
    let resolve = |name: &str| resolver.resolve_file(file, name).ok();
    let found = resolve(name);
    let is_installed = found.is_some();
    let Some(types) = types_for(name) else {
        return (name.to_string(), is_installed);
    };
    let package = found.as_ref().and_then(|found| found.package_json());
    if let (Some(found), Some(package)) = (&found, package) {
        let path = package.path();
        let package = read_json(path).unwrap_or_default();
        let own = package.get("name").and_then(Value::as_str);
        if let Some(own) = own.filter(|own| own.starts_with("@types/")) {
            return (own.to_string(), true);
        }
        let has_field = ["types", "typings", "typesVersions"]
            .iter()
            .any(|key| package.get(key).is_some());
        if has_field
            || declaration_of(&to_text(found.path())).is_some()
            || path.with_file_name("index.d.ts").is_file()
        {
            return (name.to_string(), true);
        }
    }
    let kinds = [
        "dependencies",
        "devDependencies",
        "peerDependencies",
        "optionalDependencies",
    ];
    let is_listed = || {
        kinds
            .iter()
            .any(|kind| keys(manifest, kind).contains(&types))
    };
    match resolve(&types).is_some() || is_listed() {
        true => (types, true),
        false => (name.to_string(), is_installed),
    }
}

/// The declaration files that `package.json` publishes.
fn find_entries<'m>(dir: &str, get: &dyn Fn(&str) -> Option<&'m Value>) -> Vec<String> {
    let mut found = HashSet::new();
    let mut versioned = Vec::new();
    let versions = get("typesVersions").and_then(Value::as_object);
    let versions = versions.into_iter().flatten();
    let paths = versions
        .filter_map(|(_, paths)| paths.as_object())
        .flatten();
    let targets = paths
        .filter_map(|(_, targets)| targets.as_array())
        .flatten();
    versioned.extend(targets.filter_map(Value::as_str).map(String::from));
    versioned.retain(|target| is_local(target));
    found.extend(find_declarations(dir, &versioned));

    let main = ["types", "typings", "main"].iter();
    let main = main.filter_map(|key| to_declaration(get(key)?.as_str()?));
    let main = main.filter(|target| is_local(target));
    let mut main = main.chain(["index.d.ts".to_string()]);
    let main = main.find_map(|target| {
        let path = join(dir, &target);
        Path::new(&path).is_file().then_some(path)
    });
    found.extend(main);

    if let Some(exports) = get("exports") {
        let mut targets = Vec::new();
        collect_types(exports, &mut targets);
        let files = find_declarations(dir, &targets).into_iter();
        found.extend(files.filter(|path| {
            let path = relative(dir, path).unwrap_or(path);
            is_exported(exports, &format!("./{path}"))
        }));
    }
    let mut found: Vec<String> = found.into_iter().collect();
    found.sort_unstable();
    found
}

fn is_local(target: &str) -> bool {
    let mut parts = target.split('/');
    !target.starts_with('/') && !parts.any(|part| part == ".." || part == "node_modules")
}

/// Finds declaration files, where `*` in a target also stands for several directories.
fn find_declarations(dir: &str, targets: &[String]) -> Vec<String> {
    let (patterns, files): (Vec<&String>, Vec<&String>) =
        targets.iter().partition(|target| target.contains('*'));
    let files = files.into_iter().map(|target| join(dir, target));
    let mut found: Vec<String> = files
        .filter(|path| is_declaration(path) && Path::new(path).is_file())
        .collect();
    for pattern in patterns {
        let (start, end) = pattern.split_once('*').unwrap_or((pattern, ""));
        let base = join(dir, start.rsplit_once('/').map_or("", |(base, _)| base));
        let pattern = format!("{}**/*{}", escape(start), end.replace('*', "**"));
        let globs = Globs::new([join("", &pattern)]);
        let walk = ignore::WalkBuilder::new(base)
            .standard_filters(false)
            .filter_entry(|entry| entry.file_name() != "node_modules")
            .build();
        let paths = walk.flatten().map(|entry| to_text(entry.path()));
        found.extend(paths.filter(|path| {
            is_declaration(path) && relative(dir, path).is_some_and(|path| globs.matches(path))
        }));
    }
    found
}

/// The declarations of an entry in `exports`. Conditions for types hide the others.
fn collect_types(value: &Value, found: &mut Vec<String>) {
    match value {
        Value::String(target) => {
            found.extend(to_declaration(target).filter(|target| is_local(target)));
        }
        Value::Array(items) => items.iter().for_each(|item| collect_types(item, found)),
        Value::Object(map) => {
            let is_types = |key: &str| key == "types" || key.starts_with("types@");
            let has_types = map.keys().any(|key| is_types(key));
            let targets = map.iter().filter(|(key, _)| !has_types || is_types(key));
            targets.for_each(|(_, target)| collect_types(target, found));
        }
        _ => {}
    }
}

/// Whether an entry of `exports` leads to the file, and no closer one hides it.
fn is_exported(exports: &Value, file: &str) -> bool {
    let map = exports.as_object();
    let map = map.filter(|map| map.keys().any(|key| key.starts_with('.')));
    let entries: Vec<(&str, &Value)> = match map {
        Some(map) => {
            let entries = map.iter().filter(|(key, _)| key.starts_with('.'));
            entries
                .map(|(key, target)| (key.as_str(), target))
                .collect()
        }
        None => vec![(".", exports)],
    };
    entries.into_iter().any(|(key, target)| {
        let mut targets = Vec::new();
        collect_types(target, &mut targets);
        targets.iter().any(|target| {
            if target == file {
                return true;
            }
            let Some(rest) = rest_of(target, file) else {
                return false;
            };
            let key = key.replace('*', &rest);
            let Some(found) = find_export(exports, key.into()) else {
                return false;
            };
            let mut targets = Vec::new();
            collect_types(found.target, &mut targets);
            let mut targets = targets.iter();
            targets.any(|target| target == file || rest_of(target, file).is_some())
        })
    })
}

/// What each `*` of the pattern stands for in a path.
fn rest_of(pattern: &str, path: &str) -> Option<String> {
    let count = pattern.matches('*').count();
    let length = (path.len() + count).checked_sub(pattern.len())?;
    if count == 0 || length % count > 0 {
        return None;
    }
    let start = pattern.find('*')?;
    let rest = path.get(start..start + length / count)?;
    (pattern.replace('*', rest) == path).then(|| rest.to_string())
}
