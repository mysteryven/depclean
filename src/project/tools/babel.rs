//! See https://babeljs.io/docs/options#name-normalization.

use serde_json::Value;

use super::{is_internal, names, ConfigFile, Input};
use crate::path::is_in_node_modules;

const DECORATORS: &str = "decorator-transforms";

pub fn resolve(config: &Value, _: &ConfigFile) -> Vec<Input> {
    let mut inputs = find_extended(config);
    inputs.extend(find_dependencies(config, true));
    inputs
}

/// The configurations in this one for some environments or files.
fn nested(config: &Value) -> impl Iterator<Item = &Value> {
    let environments = config.get("env").and_then(Value::as_object);
    let environments = environments.into_iter().flat_map(|map| map.values());
    let overrides = match config.get("overrides") {
        Some(Value::Array(overrides)) => overrides.as_slice(),
        Some(overrides) => std::slice::from_ref(overrides),
        None => &[],
    };
    environments.chain(overrides)
}

fn find_extended(config: &Value) -> Vec<Input> {
    let extended = config.get("extends").and_then(Value::as_str);
    let extended = extended.map(|path| Input::config("babel", path));
    let nested = nested(config).flat_map(find_extended);
    extended.into_iter().chain(nested).collect()
}

/// The presets and plugins, and what those add to the code.
pub fn find_dependencies(config: &Value, is_production: bool) -> Vec<Input> {
    let list = |key, kind| {
        let names = names(config.get(key)).into_iter();
        names.map(|name| resolve_name(name, kind)).collect()
    };
    let presets: Vec<String> = list("presets", "preset");
    let plugins: Vec<String> = list("plugins", "plugin");
    let added = |name: &str| {
        let input = Input::package(name);
        match is_production {
            true => input.production(),
            false => input,
        }
    };

    let mut inputs = Vec::new();
    if plugins
        .iter()
        .any(|name| name == "@babel/plugin-transform-runtime")
    {
        inputs.push(added("@babel/runtime").optional(true));
    }
    // See https://babeljs.io/docs/babel-preset-env#usebuiltins, and `corejs` of the
    // other. These add imports to the code.
    let options = |key: &'static str, kind: &'static str, wanted: &'static str| {
        let items = config.get(key).and_then(Value::as_array);
        let items = items.into_iter().flatten().filter(move |item| {
            let name = item.get(0).and_then(Value::as_str);
            name.is_some_and(|name| resolve_name(name, kind) == wanted)
        });
        items.filter_map(|item| item.get(1))
    };
    for options in options("presets", "preset", "@babel/preset-env") {
        if options.get("useBuiltIns").is_some_and(Value::is_string) {
            inputs.push(added("core-js").optional(true));
        }
    }
    for options in options("plugins", "plugin", "@babel/plugin-transform-runtime") {
        let version = options.get("corejs");
        let version = version.map(|value| value.get("version").unwrap_or(value));
        let version = version.map(|value| value.to_string().trim_matches('"').to_string());
        if let Some(version) = version.filter(|version| matches!(version.as_str(), "2" | "3")) {
            let name = format!("@babel/runtime-corejs{version}");
            inputs.push(added(&name).optional(true));
        }
    }
    let items = config.get("plugins").and_then(Value::as_array);
    if items.into_iter().flatten().any(imports_decorators) {
        inputs.push(added(DECORATORS));
    }
    let names = presets.into_iter().chain(plugins);
    inputs.extend(names.map(|name| {
        let is_optional = is_in_node_modules(&name);
        Input::module(name).optional(is_optional)
    }));
    inputs.extend(nested(config).flat_map(|config| find_dependencies(config, is_production)));
    inputs
}

fn imports_decorators(plugin: &Value) -> bool {
    let name = plugin.get(0).and_then(Value::as_str);
    let name = name.map(|name| resolve_name(name, "plugin"));
    let is_decorators = name.is_some_and(|name| name.split('/').next() == Some(DECORATORS));
    is_decorators
        && plugin
            .pointer("/1/runtime/import")
            .is_some_and(Value::is_string)
}

fn resolve_name(name: &str, kind: &str) -> String {
    if is_internal(name) || crate::path::is_absolute(name) {
        return name.to_string();
    }
    if let Some(name) = name.strip_prefix("module:") {
        return name.to_string();
    }
    let parts: Vec<&str> = name.split('/').collect();
    match parts[..] {
        [scope] if scope.starts_with('@') => format!("{scope}/babel-{kind}"),
        ["@babel", id] if !id.starts_with(kind) => format!("@babel/{kind}-{id}"),
        ["@babel", _] => name.to_string(),
        [scope, id] if scope.starts_with('@') && !id.contains(&format!("babel-{kind}")) => {
            format!("{scope}/babel-{kind}-{id}")
        }
        [id] if !id.starts_with(&format!("babel-{kind}")) => format!("babel-{kind}-{id}"),
        _ => name.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        let cases = [
            ("a", "babel-plugin-a"),
            ("babel-plugin-a", "babel-plugin-a"),
            ("module:a", "a"),
            ("./a", "./a"),
            ("a/b", "a/b"),
            ("@a", "@a/babel-plugin"),
            ("@a/b", "@a/babel-plugin-b"),
            ("@a/babel-plugin", "@a/babel-plugin"),
            ("@a/b/c", "@a/b/c"),
            ("@babel/a", "@babel/plugin-a"),
            ("@babel/plugin-a", "@babel/plugin-a"),
        ];
        for (name, expected) in cases {
            assert_eq!(resolve_name(name, "plugin"), expected, "{name}");
        }
    }
}
