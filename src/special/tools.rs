//! Tools with a configuration file that is simple to read.

use std::path::Path;

use serde_json::Value;

use super::File;
use crate::{
    package::package_name,
    value::{parse_json, parse_yaml, strings},
};

pub fn istanbul(file: &File) -> Vec<String> {
    let config = match file.name {
        ".nycrc" | ".nycrc.json" | ".nycrc.yml" | ".nycrc.yaml" | "nyc.config.js" => file.config(),
        _ => file
            .manifest
            .and_then(|manifest| manifest.get("nyc"))
            .cloned(),
    };
    let config = config.unwrap_or_default();
    let packages = strings(config.get("extends"))
        .into_iter()
        .filter_map(package_name);
    packages.filter(|name| file.has_dep(name)).collect()
}

pub fn serverless(file: &File) -> Vec<String> {
    if file.name != "serverless.yml" {
        return Vec::new();
    }
    let Some(config) = parse_yaml(file.source) else {
        return Vec::new();
    };
    let plugins = strings(config.get("plugins"))
        .into_iter()
        .filter_map(package_name);
    std::iter::once("serverless".to_string())
        .chain(plugins)
        .collect()
}

pub fn tslint(file: &File) -> Vec<String> {
    const PRETTIER: &str = "tslint-plugin-prettier";
    let config = match file.name {
        "tslint.json" | "tslint.yml" | "tslint.yaml" => file.config(),
        _ => file.script_config("tslint", &["--config", "-c"]),
    };
    let Some(config) = config.filter(Value::is_object) else {
        return Vec::new();
    };
    let presets = strings(config.get("extends"))
        .into_iter()
        .filter(|preset| !preset.starts_with("tslint:"));
    let has_prettier = config.pointer("/rules/prettier") == Some(&Value::Bool(true));
    let rules = strings(config.get("rulesDirectory"))
        .into_iter()
        .map(|dir| dir.trim_start_matches("./"))
        .map(|dir| dir.strip_prefix("node_modules/").unwrap_or(dir))
        .filter(|dir| *dir != PRETTIER || has_prettier);
    let packages = presets
        .chain(rules)
        .filter(|name| !Path::new(name).is_absolute())
        .filter_map(package_name);
    std::iter::once("tslint".to_string())
        .chain(packages)
        .collect()
}

pub fn is_tsconfig(name: &str) -> bool {
    let rest = name.split_once("tsconfig").map(|(_, rest)| rest);
    rest.is_some_and(|rest| rest.starts_with('.') && rest.contains(".json"))
}

pub fn ttypescript(file: &File) -> Vec<String> {
    if !is_tsconfig(file.name) {
        return Vec::new();
    }
    let config = parse_json(file.source).unwrap_or_default();
    let plugins = config
        .pointer("/compilerOptions/plugins")
        .and_then(Value::as_array);
    let transforms = plugins
        .into_iter()
        .flatten()
        .filter_map(|plugin| plugin.get("transform")?.as_str())
        .filter_map(package_name);
    transforms.filter(|name| file.has_dep(name)).collect()
}
