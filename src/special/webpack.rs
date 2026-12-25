use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use super::File;

pub fn is_config(name: &str) -> bool {
    static CONFIG: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"webpack(\..+)?\.conf(ig)?\.(babel\.)?[jt]s").unwrap());
    matches!(name, "next.config.js" | "styleguide.config.js") || CONFIG.is_match(name)
}

pub fn parse(file: &File) -> Vec<String> {
    if !is_config(file.name) {
        return Vec::new();
    }
    let Some(config) = file.config() else {
        return Vec::new();
    };
    let config = match file.name {
        "next.config.js" => config.get("webpack"),
        "styleguide.config.js" => config.get("webpackConfig"),
        _ => Some(&config),
    };
    let mut found = Vec::new();
    match config {
        Some(Value::Array(configs)) => {
            for config in configs {
                check(config, file, &mut found);
            }
        }
        Some(config) => check(config, file, &mut found),
        None => {}
    }
    found
}

fn check(config: &Value, file: &File, found: &mut Vec<String>) {
    if let Some(module) = config.get("module") {
        // The first three are from webpack 1.
        for property in ["loaders", "preLoaders", "postLoaders"] {
            if let Some(loaders) = module.get(property) {
                add_loaders(loaders, file, found);
            }
        }
        if let Some(rules) = module.get("rules") {
            add_rules(rules, file, found);
        }
    }
    if let Some(entry) = config.get("entry") {
        add_entries(entry, file, found);
    }
}

fn add_rules(rules: &Value, file: &File, found: &mut Vec<String>) {
    for rule in rules.as_array().into_iter().flatten() {
        for property in ["loaders", "use", "loader"] {
            if let Some(loaders) = rule.get(property) {
                add_loaders(loaders, file, found);
            }
        }
        // `{ loader, options }` is short for `{ use: { loader, options } }`.
        add_presets(rule, file, found);
        for property in ["oneOf", "rules"] {
            if let Some(rules) = rule.get(property) {
                add_rules(rules, file, found);
            }
        }
    }
}

fn add_loaders(loaders: &Value, file: &File, found: &mut Vec<String>) {
    match loaders {
        Value::String(names) => {
            for name in names.split('!') {
                let name = name.split('?').next().unwrap_or(name);
                let packages = [
                    format!("{name}-webpack-loader"),
                    format!("{name}-web-loader"),
                    format!("{name}-loader"),
                    name.to_string(),
                ];
                found.extend(packages.into_iter().find(|name| file.has_dep(name)));
            }
        }
        Value::Array(items) => {
            for item in items {
                add_loaders(item, file, found);
            }
        }
        Value::Object(loader) => {
            let names = loader.get("loader").filter(|name| name.is_string());
            if let Some(names) = names.or_else(|| loader.get("loaders")) {
                add_loaders(names, file, found);
            }
            add_presets(loaders, file, found);
        }
        _ => {}
    }
}

fn add_presets(loader: &Value, file: &File, found: &mut Vec<String>) {
    if loader.get("loader").and_then(Value::as_str) != Some("babel-loader") {
        return;
    }
    let presets = loader.pointer("/options/presets").and_then(Value::as_array);
    let names = presets
        .into_iter()
        .flatten()
        .filter_map(|preset| preset.as_str().or_else(|| preset.get(0)?.as_str()));
    found.extend(names.filter(|name| file.has_dep(name)).map(String::from));
}

fn add_entries(entry: &Value, file: &File, found: &mut Vec<String>) {
    match entry {
        Value::String(name) if file.has_dep(name) => found.push(name.clone()),
        Value::Array(items) => items.iter().for_each(|item| add_entries(item, file, found)),
        Value::Object(map) => map.values().for_each(|item| add_entries(item, file, found)),
        _ => {}
    }
}
