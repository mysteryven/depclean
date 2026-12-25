use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use super::File;
use crate::{package::package_name, value::strings};

/// The options that can have package names.
const OPTIONS: &[&str] = &[
    "dependencyExtractor",
    "preset",
    "prettierPath",
    "reporters",
    "runner",
    "setupFiles",
    "setupFilesAfterEnv",
    "snapshotResolver",
    "snapshotSerializers",
    "testEnvironment",
    "testResultsProcessor",
    "testRunner",
    "transform",
    "watchPlugins",
];

pub fn is_config(name: &str) -> bool {
    static CONFIG: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^jest\.([^.]+\.)?conf(ig)?\.(cjs|mjs|js|json|ts)$").unwrap());
    CONFIG.is_match(name)
}

pub fn parse(file: &File) -> Vec<String> {
    let mut found = Vec::new();
    if is_config(file.name) {
        if let Some(config) = file.config() {
            check(&config, file, &mut found);
        }
    } else if file.is_root_manifest() {
        if let Some(config) = file.manifest.and_then(|manifest| manifest.get("jest")) {
            check(config, file, &mut found);
        }
    }
    found
}

fn check(config: &Value, file: &File, found: &mut Vec<String>) {
    for (option, prefix) in [
        ("runner", "jest-runner-"),
        ("watchPlugins", "jest-watch-"),
        ("testEnvironment", "jest-environment-"),
    ] {
        let names = names(config.get(option));
        let is_used = |dep: &&String| {
            let short = dep.strip_prefix(prefix);
            names.iter().any(|name| dep == name || short == Some(name))
        };
        found.extend(file.deps.iter().filter(is_used).cloned());
    }
    for option in OPTIONS {
        let value = config.get(option);
        let names = match value {
            // Patterns with their transformers.
            Some(Value::Object(map)) => map.values().filter_map(first_string).collect(),
            _ => names(value),
        };
        let packages = names.iter().filter_map(|name| {
            // `<rootDir>/node_modules/a/b` is `a`.
            let path = name.rsplit("node_modules/").next().unwrap_or(name);
            package_name(path)
        });
        found.extend(packages.filter(|name| file.has_dep(name)));
    }
    if let Some(Value::Array(projects)) = config.get("projects") {
        for project in projects {
            check(project, file, found);
        }
    }
}

fn names(value: Option<&Value>) -> Vec<&str> {
    match value {
        Some(Value::Array(items)) => items.iter().filter_map(first_string).collect(),
        value => strings(value),
    }
}

/// A name, or the name in `[name, options]`.
fn first_string(value: &Value) -> Option<&str> {
    value.as_str().or_else(|| value.get(0)?.as_str())
}
