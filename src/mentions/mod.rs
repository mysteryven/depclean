//! Finds declared packages that the project names outside of its imports: in
//! configuration files, scripts, CI and styles. This doesn't need to know each
//! tool, so it also works for new ones.
//!
//! A mention only shows that a declared package is used. It never makes a
//! package count as missing.

use std::path::Path;

use serde_json::Value;

use crate::{package::package_name, scan, value};

mod companions;
mod files;
mod literals;
mod names;

pub use companions::{add_companions, companions_of};
pub use files::Kind;
pub use names::Index;
use names::Names;

/// The parts of `package.json` that describe the project itself.
const DESCRIPTIVE: &[&str] = &[
    "author",
    "bin",
    "browser",
    "bugs",
    "bundleDependencies",
    "bundledDependencies",
    "catalog",
    "catalogs",
    "contributors",
    "depcheck",
    "dependencies",
    "dependenciesMeta",
    "description",
    "devDependencies",
    "engines",
    "exports",
    "files",
    "homepage",
    "imports",
    "keywords",
    "knip",
    "license",
    "main",
    "module",
    "name",
    "optionalDependencies",
    "overrides",
    "packageManager",
    "peerDependencies",
    "peerDependenciesMeta",
    "pnpm",
    "publishConfig",
    "repository",
    "resolutions",
    "scripts",
    "trustedDependencies",
    "types",
    "typings",
    "version",
    "workspaces",
];

/// Finds packages that strings in any code name. Names without a `-`, `/` or
/// `.` don't count, because they may be ordinary words.
pub fn find_in_code(source: &str, deps: &[String]) -> Vec<String> {
    let is_distinctive = |name: &String| name.contains(['-', '/', '.']);
    let mut found = Vec::new();
    literals::visit(source, &mut |text| {
        let name = Some(text).filter(|text| text.len() < 100);
        let name = name.and_then(package_name);
        found.extend(name.filter(|name| is_distinctive(name) && deps.contains(name)));
    });
    found
}

/// Finds what the file mentions.
pub fn find(path: &Path, kind: Kind, source: &str, index: &Index) -> Vec<String> {
    let mut names = Names::new(index, files::tool(path));
    match kind {
        Kind::Manifest => {
            let manifest = value::parse_json(source).unwrap_or_default();
            find_in_manifest(&manifest, &mut names);
        }
        Kind::Script => literals::visit(source, &mut |text| names.add_literal(text)),
        Kind::Data => {
            // Windows paths
            let source = source.replace("\\\\", "/");
            for line in lines(&source) {
                names.add_command(line);
            }
        }
        Kind::TsConfig => {
            let mut config = value::parse_json(source).unwrap_or_default();
            if let Some(Value::Object(options)) = config.get_mut("compilerOptions") {
                // These rename imports.
                options.remove("paths");
            }
            add_strings(&config, &mut names);
            names.add_package("typescript");
        }
        Kind::Style => {
            for name in literals::style_imports(source) {
                names.add_package(name);
            }
        }
        Kind::Markup => {
            for name in scan::scan_text(source) {
                names.add_package(&name);
            }
        }
    }
    for name in files::compilers(path, source) {
        names.add_package(name);
    }
    names.found
}

fn find_in_manifest(manifest: &Value, names: &mut Names) {
    let scripts = manifest.get("scripts").and_then(Value::as_object);
    names.scripts = scripts
        .into_iter()
        .flatten()
        .map(|(name, _)| name.clone())
        .collect();
    for command in scripts.into_iter().flat_map(|scripts| scripts.values()) {
        names.add_command(command.as_str().unwrap_or_default());
    }
    for (property, value) in manifest.as_object().into_iter().flatten() {
        if !DESCRIPTIVE.contains(&property.as_str()) {
            // `simple-git-hooks: {...}` is for the package of that name.
            names.add_package(property);
            names.set_tool(property.to_lowercase());
            add_strings(value, names);
        }
    }
}

/// Adds the keys too, because many tools map names to options.
fn add_strings(value: &Value, names: &mut Names) {
    match value {
        Value::String(text) => names.add_literal(text),
        Value::Array(items) => items.iter().for_each(|item| add_strings(item, names)),
        Value::Object(map) => {
            for (key, value) in map {
                if value != &Value::Bool(false) {
                    names.add_literal(key);
                    add_strings(value, names);
                }
            }
        }
        _ => {}
    }
}

/// The lines without their comments.
fn lines(source: &str) -> impl Iterator<Item = &str> {
    source.lines().filter_map(|line| {
        let line = line.trim();
        let is_comment = line.starts_with("//") || line.starts_with('#');
        let end = line
            .find(" #")
            .or_else(|| line.find(" // "))
            .unwrap_or(line.len());
        (!is_comment).then(|| &line[..end])
    })
}
