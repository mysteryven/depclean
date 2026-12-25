//! What `tsconfig.json` uses besides files: other configurations and packages.

use serde_json::Value;

use super::{
    commands::{Input, Kind},
    config::Workspace,
    path::{dirname, join},
};
use crate::{package::keys, value};

const PACKAGES: [&str; 3] = [
    "typescript",
    "@typescript/native",
    "@typescript/native-preview",
];

/// Whether the workspace uses TypeScript, or `None` if the configuration says that
/// it doesn't.
pub fn is_enabled(workspace: &Workspace) -> Option<bool> {
    match workspace.setting("typescript") {
        Some(Value::Bool(false)) => None,
        Some(_) => Some(true),
        None => Some(["dependencies", "devDependencies"].iter().any(|kind| {
            let names = keys(&workspace.manifest, kind);
            names.iter().any(|name| PACKAGES.contains(&name.as_str()))
        })),
    }
}

/// The configurations of a workspace.
pub fn configs(workspace: &Workspace) -> Vec<String> {
    let setting = workspace.setting("typescript");
    let given = match setting {
        Some(Value::Object(setting)) => setting.get("config"),
        setting => setting,
    };
    let mut names = value::strings(given);
    if names.is_empty() {
        names.push("tsconfig.json");
    }
    let names = names.into_iter();
    names.map(|name| join(&workspace.dir, name)).collect()
}

/// Finds what the configuration at `path` uses. `dir` is where the workspace is.
pub fn find(config: &Value, path: &str, dir: &str) -> Vec<Input> {
    let to_config = |name: String| Input::new(Kind::Config("typescript"), name);
    let mut inputs: Vec<Input> = Vec::new();
    let mappers = config.get("contentMappers").and_then(Value::as_array);
    let mappers = mappers.into_iter().flatten();
    let mappers = mappers.filter_map(|mapper| mapper.get("package")?.as_str());
    inputs.extend(mappers.map(|name| Input::new(Kind::Package, name)));

    let bases = value::strings(config.get("extends")).into_iter();
    inputs.extend(bases.map(|base| to_config(base.to_string())));
    let references = config.get("references").and_then(Value::as_array);
    let references = references.into_iter().flatten();
    let references = references.filter_map(|reference| reference.get("path")?.as_str());
    inputs.extend(references.map(|path_to| {
        to_config(match path_to.ends_with(".json") {
            true => path_to.to_string(),
            false => join(&join(dirname(path), path_to), "tsconfig.json"),
        })
    }));

    let Some(options) = config.get("compilerOptions") else {
        return inputs;
    };
    let mut add = |kind, name: &str, is_production, is_type_only| {
        if !name.is_empty() {
            inputs.push(Input {
                is_production,
                is_type_only,
                credits_owner: true,
                dir: Some(dir.to_string()),
                ..Input::new(kind, name)
            });
        }
    };
    let types = value::strings(options.get("types")).into_iter();
    for name in types.filter(|name| *name != "*") {
        add(Kind::Module, name, false, true);
    }
    let plugins = options.get("plugins").and_then(Value::as_array);
    for plugin in plugins.into_iter().flatten() {
        let name = plugin.get("name").and_then(Value::as_str);
        add(Kind::Package, name.unwrap_or_default(), false, false);
    }
    if options.get("importHelpers").and_then(Value::as_bool) == Some(true) {
        add(Kind::Package, "tslib", true, false);
    }
    if let Some(name) = options.get("jsxImportSource").and_then(Value::as_str) {
        add(Kind::Package, name, true, false);
    }
    inputs
}
