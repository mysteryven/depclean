//! See https://www.typescriptlang.org/tsconfig.

use serde_json::Value;

use super::{ConfigFile, Input, Plugin};
use crate::{path::join, value::strings};

pub const PLUGIN: Plugin = Plugin {
    name: "typescript",
    enablers: &[
        "typescript",
        "@typescript/native",
        "@typescript/native-preview",
        // Reads the same configuration.
        "tsrs",
    ],
    config: &["tsconfig.json"],
    resolve_config: Some(resolve),
    ..super::PLUGIN
};

fn resolve(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let list = |key| {
        config
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
    };
    let mut inputs = Vec::new();
    let mappers = list("contentMappers").filter_map(|mapper| mapper.get("package")?.as_str());
    inputs.extend(mappers.map(Input::package));
    let extended = strings(config.get("extends")).into_iter();
    inputs.extend(extended.map(|path| Input::config("typescript", path)));
    let references = list("references").filter_map(|reference| reference.get("path")?.as_str());
    inputs.extend(references.map(|path| {
        let path = match path.ends_with(".json") {
            true => path.to_string(),
            false => join(file.dir(), &join(path, "tsconfig.json")),
        };
        Input::config("typescript", path)
    }));

    let Some(options) = config.get("compilerOptions") else {
        return inputs;
    };
    // TypeScript looks for these from the workspace, also for a shared file.
    let shared = |input: Input| Input {
        is_shared: true,
        ..input.within(file.project.dir)
    };
    let types = strings(options.get("types")).into_iter();
    inputs.extend(types.filter(|name| *name != "*").map(|name| Input {
        is_type_only: true,
        ..shared(Input::module(name))
    }));
    let plugins = options.get("plugins").and_then(Value::as_array);
    let plugins = plugins.into_iter().flatten();
    let plugins = plugins.filter_map(|plugin| plugin.get("name")?.as_str());
    inputs.extend(plugins.map(|name| shared(Input::package(name))));
    if options.get("importHelpers").and_then(Value::as_bool) == Some(true) {
        inputs.push(shared(Input::package("tslib").production()));
    }
    if let Some(source) = options.get("jsxImportSource").and_then(Value::as_str) {
        inputs.push(shared(Input::package(source).production()));
    }
    inputs
}
