use std::{collections::HashMap, fs};

use serde_json::Value;

use super::File;
use crate::{
    package::resolve_module,
    value::{parse_module, strings},
};

pub fn parse(file: &File) -> Vec<String> {
    let is_config = matches!(file.name, "karma.conf.js" | "karma.conf.ts")
        && [file.root.to_path_buf(), file.root.join(".config")]
            .iter()
            .any(|dir| file.path.parent() == Some(dir));
    if !is_config {
        return Vec::new();
    }
    let config = file.config().unwrap_or_default();
    let explicit = strings(config.get("plugins"));
    let deps = file.deps.iter().map(String::as_str);
    let plugins = deps.filter(|dep| dep.starts_with("karma-")).chain(explicit);
    let provided = provided_by(plugins, file);

    let preprocessors = match config.get("preprocessors") {
        Some(Value::Object(map)) => map
            .values()
            .flat_map(|names| strings(Some(names)))
            .collect(),
        _ => Vec::new(),
    };
    [
        ("framework", strings(config.get("frameworks"))),
        ("launcher", strings(config.get("browsers"))),
        ("preprocessor", preprocessors),
        ("reporter", strings(config.get("reporters"))),
    ]
    .into_iter()
    .flat_map(|(kind, names)| names.into_iter().map(move |name| format!("{kind}:{name}")))
    .filter_map(|name| provided.get(&name).cloned())
    .collect()
}

/// Plugins export what they provide, such as `{ "framework:mocha": [...] }`.
fn provided_by<'a>(plugins: impl Iterator<Item = &'a str>, file: &File) -> HashMap<String, String> {
    let mut provided = HashMap::new();
    for plugin in plugins {
        let exports = || {
            let package = file.packages.find(plugin, file.root)?;
            let path = resolve_module(&package.dir)?;
            parse_module(&path, &fs::read_to_string(&path).ok()?)
        };
        if let Some(Value::Object(exports)) = exports() {
            let names = exports
                .into_iter()
                .map(|(name, _)| (name, plugin.to_string()));
            provided.extend(names);
        }
    }
    provided
}
