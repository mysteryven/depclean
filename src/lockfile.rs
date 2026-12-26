//! What lockfiles say about packages. This is for projects that aren't installed.

use std::{collections::HashMap, fs, path::Path, sync::Arc};

use serde_json::{Map, Value};

use crate::{package::package_name, value::parse_json};

/// Parts of the `package.json` of each package, by its name.
pub type Locked = HashMap<String, Arc<Value>>;

const SECTIONS: &[&str] = &["bin", "optionalDependencies", "peerDependencies"];

pub fn read(root: &Path) -> Locked {
    let read = |file: &str| fs::read_to_string(root.join(file)).ok();
    let mut found = HashMap::new();
    if let Some(source) = read("package-lock.json").or_else(|| read("npm-shrinkwrap.json")) {
        read_npm(&source, &mut found);
    } else if let Some(source) = read("bun.lock") {
        read_bun(&source, &mut found);
    } else if let Some(source) = read("pnpm-lock.yaml") {
        read_lines(&source, 2, &mut found);
    } else if let Some(source) = read("yarn.lock") {
        read_lines(&source, 0, &mut found);
    }
    let found = found.into_iter();
    found
        .map(|(name, manifest)| (name, Arc::new(Value::Object(manifest))))
        .collect()
}

type Manifests = HashMap<String, Map<String, Value>>;

/// There can be several versions of a package. Whatever one of them has counts.
fn add(found: &mut Manifests, package: &str, section: &str, names: Map<String, Value>) {
    let manifest = found.entry(package.to_string()).or_default();
    let known = manifest
        .entry(section)
        .or_insert_with(|| Map::new().into())
        .as_object_mut();
    known.into_iter().for_each(|known| {
        known.extend(names.clone());
    });
}

fn add_sections(found: &mut Manifests, package: &str, manifest: &Value) {
    for section in SECTIONS {
        if let Some(Value::Object(names)) = manifest.get(section) {
            add(found, package, section, names.clone());
        }
    }
}

/// `"packages": { "node_modules/a": { "peerDependencies": { … } } }`
fn read_npm(source: &str, found: &mut Manifests) {
    let lock = parse_json(source).unwrap_or_default();
    let packages = lock.get("packages").and_then(Value::as_object);
    for (path, manifest) in packages.into_iter().flatten() {
        if let Some((_, name)) = path.rsplit_once("node_modules/") {
            add_sections(found, name, manifest);
        }
    }
}

/// `"packages": { "a": ["a@1.0.0", "", { "peerDependencies": { … } }, "sha512-…"] }`
fn read_bun(source: &str, found: &mut Manifests) {
    let lock = parse_json(source).unwrap_or_default();
    let packages = lock.get("packages").and_then(Value::as_object);
    for entry in packages.into_iter().flatten().map(|(_, entry)| entry) {
        let mut parts = entry.as_array().into_iter().flatten();
        let name = parts.next().and_then(Value::as_str).and_then(locked_name);
        if let Some((name, manifest)) = name.zip(parts.find(|part| part.is_object())) {
            add_sections(found, &name, manifest);
        }
    }
}

/// The files of pnpm and Yarn are far too large for a YAML parser, and always
/// have this form, with more indentation in those of pnpm:
///
/// ```yaml
/// "a@npm:^1.0.0":
///   peerDependencies:
///     b: ^1.0.0
/// ```
fn read_lines(source: &str, indentation: usize, found: &mut Manifests) {
    let mut package = None;
    let mut section = "";
    for line in source.lines() {
        let text = line.trim_start();
        let Some(depth) = (line.len() - text.len()).checked_sub(indentation) else {
            (package, section) = (None, "");
            continue;
        };
        match depth {
            0 => (package, section) = (locked_name(text), ""),
            2 => section = text.trim_end_matches(':'),
            4 if SECTIONS.contains(&section) => {
                let name = text.split([':', ' ']).next().unwrap_or(text);
                let names = Map::from_iter([(unquote(name).to_string(), Value::Null)]);
                if let Some(package) = &package {
                    add(found, package, section, names);
                }
            }
            _ => {}
        }
    }
}

fn unquote(text: &str) -> &str {
    text.trim_matches(['"', '\''])
}

/// The package of `"@a/b@npm:^1.0.0"`, `'@a/b@1.0.0'` or `/@a/b/1.0.0`.
fn locked_name(text: &str) -> Option<String> {
    let text = unquote(text).trim_start_matches('/');
    let end = text.get(1..)?.find('@').map_or(text.len(), |end| end + 1);
    package_name(text[..end].trim_end_matches(':'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_lines() {
        let yarn = "__metadata:\n  version: 8\n\n\"@a/b@npm:^1.0.0, @a/b@npm:^2.0.0\":\n  \
                    version: 2.0.0\n  dependencies:\n    d: ^1.0.0\n  peerDependencies:\n    \
                    \"@c/d\": ^1.0.0\n    e: \"*\"\n  bin:\n    run: ./run.js\n";
        let pnpm = "importers:\n\n  .:\n    dependencies:\n      a:\n        specifier: 1\n\n\
                    packages:\n\n  '@a/b@2.0.0':\n    resolution: {integrity: sha512}\n    \
                    peerDependencies:\n      '@c/d': ^1.0.0\n      e: '*'\n\n  f@1.0.0:\n    \
                    peerDependencies:\n      g: 1\n";
        let peers = |source: &str, indentation: usize, name: &str| {
            let mut found = HashMap::new();
            read_lines(source, indentation, &mut found);
            let names = found.get(name)?.get("peerDependencies")?.as_object()?;
            Some(names.keys().cloned().collect::<Vec<_>>())
        };
        let expected = Some(vec!["@c/d".to_string(), "e".to_string()]);
        assert_eq!(peers(yarn, 0, "@a/b"), expected);
        assert_eq!(peers(pnpm, 2, "@a/b"), expected);
        assert_eq!(peers(pnpm, 2, "f"), Some(vec!["g".to_string()]));
        assert_eq!(peers(pnpm, 2, "g"), None);
    }

    #[test]
    fn names() {
        let cases = [
            ("\"@a/b@npm:^1.0.0, @a/b@npm:^2.0.0\":", "@a/b"),
            ("a@^1.0.0:", "a"),
            ("/@a/b/1.0.0:", "@a/b"),
            ("/a/1.0.0:", "a"),
            ("a@npm:@b/c@1.0.0", "a"),
        ];
        for (text, name) in cases {
            assert_eq!(locked_name(text).as_deref(), Some(name), "{text}");
        }
    }
}
