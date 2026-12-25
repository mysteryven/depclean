use serde_json::Value;

use super::File;
use crate::value::parse_module;

pub fn parse(file: &File) -> Vec<String> {
    if file.name != "gatsby-config.js" {
        return Vec::new();
    }
    let config = parse_module(file.path, file.source).unwrap_or_default();
    let mut found = Vec::new();
    collect_plugins(&config, &mut found);
    found
}

/// Plugins are names or `{ resolve, options }`, and options can have plugins.
fn collect_plugins(config: &Value, found: &mut Vec<String>) {
    let Some(Value::Array(plugins)) = config.get("plugins") else {
        return;
    };
    for plugin in plugins {
        let name = plugin.get("resolve").unwrap_or(plugin);
        found.extend(name.as_str().map(String::from));
    }
    for plugin in plugins {
        if let Some(options) = plugin.get("options") {
            collect_plugins(options, found);
        }
    }
}
