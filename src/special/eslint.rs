use std::{collections::HashSet, fs, path::PathBuf};

use serde_json::Value;

use super::File;
use crate::{
    package::{keys, package_name, resolve_module},
    value::{parse_config, strings},
};

pub fn parse(file: &File) -> Vec<String> {
    let is_config = matches!(
        file.name,
        ".eslintrc"
            | ".eslintrc.json"
            | ".eslintrc.js"
            | ".eslintrc.cjs"
            | ".eslintrc.yml"
            | ".eslintrc.yaml"
    );
    let config = if is_config {
        parse_config(file.path, file.source)
    } else {
        file.script_config("eslint", &["--config", "-c"])
            .or_else(|| {
                let manifest = file.manifest.filter(|_| file.is_root_manifest())?;
                manifest.get("eslintConfig").cloned()
            })
    };
    config.map_or_else(Vec::new, |config| {
        check(&config, file, &[], &mut HashSet::new())
    })
}

/// `included` are the dependencies of the preset itself. The project doesn't
/// have to declare those.
fn check(
    config: &Value,
    file: &File,
    included: &[String],
    seen: &mut HashSet<PathBuf>,
) -> Vec<String> {
    let overrides = match config.get("overrides") {
        Some(Value::Array(overrides)) => overrides.as_slice(),
        _ => &[],
    };
    let configs = || std::iter::once(config).chain(overrides);
    let all =
        |property: &'static str| configs().flat_map(move |config| strings(config.get(property)));

    let mut found: Vec<String> = all("parser").map(String::from).collect();
    found.extend(all("plugins").map(|plugin| normalize(plugin, "eslint-plugin")));

    let mut presets: Vec<String> = Vec::new();
    for preset in all("extends") {
        if !matches!(preset, "eslint:recommended" | "eslint:all") {
            presets.push(resolve_preset(preset));
        }
        if preset == "plugin:prettier/recommended" {
            presets.push("eslint-config-prettier".to_string());
        }
    }
    let is_path = |preset: &str| preset.starts_with(['.', '/']);
    let packages = presets.iter().filter(|preset| !is_path(preset));
    found.extend(packages.filter_map(|preset| package_name(preset)));

    for preset in &presets {
        let (path, included) = if is_path(preset) {
            (file.root.join(preset), Vec::new())
        } else {
            let Some(name) = package_name(preset) else {
                continue;
            };
            let Some(package) = file.packages.find(&name, file.root) else {
                continue;
            };
            let subpath = preset[name.len()..].trim_start_matches('/');
            (
                package.dir.join(subpath),
                keys(&package.manifest, "dependencies"),
            )
        };
        let Some(path) = resolve_module(&path) else {
            continue;
        };
        // Presets can extend each other.
        if !seen.insert(path.clone()) {
            continue;
        }
        let source = fs::read_to_string(&path).unwrap_or_default();
        if let Some(config) = parse_config(&path, &source) {
            found.extend(check(&config, file, &included, seen));
        }
    }
    found.retain(|dep| !included.contains(dep));

    for config in configs() {
        let resolvers = config
            .get("settings")
            .map(|settings| keys(settings, "import/resolver"))
            .unwrap_or_default();
        // The others are part of `eslint-plugin-import`.
        let resolvers = resolvers
            .iter()
            .filter(|name| !matches!(name.as_str(), "node" | "webpack"));
        found.extend(resolvers.map(|name| format!("eslint-import-resolver-{name}")));
    }
    found
}

fn resolve_preset(preset: &str) -> String {
    if preset.starts_with(['.', '/']) {
        return preset.to_string();
    }
    match preset.strip_prefix("plugin:") {
        Some(plugin) => {
            let name = plugin.rsplit_once('/').map_or(plugin, |(name, _)| name);
            normalize(name, "eslint-plugin")
        }
        None => normalize(preset, "eslint-config"),
    }
}

/// Expands the short name of a package: `a` is `eslint-plugin-a`, `@a` is
/// `@a/eslint-plugin`, and `@a/b` is `@a/eslint-plugin-b`.
fn normalize(name: &str, prefix: &str) -> String {
    // ESLint accepts Windows separators.
    let name = &name.replace('\\', "/");
    let is_full = |name: &str| {
        name.strip_prefix(prefix)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
    };
    if !name.starts_with('@') {
        let is_full = name
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('-'));
        return if is_full {
            name.to_string()
        } else {
            format!("{prefix}-{name}")
        };
    }
    match name.split_once('/') {
        None => format!("{name}/{prefix}"),
        Some((scope, "")) => format!("{scope}/{prefix}"),
        Some((_, rest)) if is_full(rest.split('/').next().unwrap_or(rest)) => name.to_string(),
        Some((scope, rest)) => format!("{scope}/{prefix}-{rest}"),
    }
}
