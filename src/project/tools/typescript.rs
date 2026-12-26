//! See https://www.typescriptlang.org/tsconfig.

use serde_json::Value;

use super::{
    items, markdown::mdx_options, module_or_package, quote, texts, ConfigFile, Input, Project,
};
use crate::{path::join, value::strings};

pub fn resolve(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let list = |key| {
        config
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
    };
    let tool = match file.key {
        "tsrs" => "tsrs",
        _ => "typescript",
    };
    let mut inputs = Vec::new();
    for mapper in items(config.get("contentMappers")) {
        let name = mapper.get("package").and_then(Value::as_str);
        inputs.extend(name.map(Input::package));
        if matches!(name, Some("mdx-content-mapper" | "@mdx-js/content-mapper")) {
            inputs.extend(mapper.get("options").into_iter().flat_map(mdx_options));
        }
    }
    let node = config.get("ts-node");
    let node = node.filter(|_| file.project.uses("ts-node"));
    inputs.extend(node.into_iter().flat_map(ts_node));
    let extended = strings(config.get("extends")).into_iter();
    inputs.extend(extended.map(|path| Input::config(tool, path)));
    let references = list("references").filter_map(|reference| reference.get("path")?.as_str());
    inputs.extend(references.map(|path| {
        let path = match path.ends_with(".json") {
            true => path.to_string(),
            false => join(file.dir(), &join(path, "tsconfig.json")),
        };
        Input::config(tool, path)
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

/// See https://typestrong.org/ts-node/docs/options.
fn ts_node(options: &Value) -> Vec<Input> {
    let mut names = strings(options.get("require"));
    names.extend(options.get("compiler").and_then(Value::as_str));
    // The first item is its name, and the others are options.
    names.extend(texts(options.get("transpiler")).first());
    names.into_iter().map(module_or_package).collect()
}

/// The command that `package.json` has for TypeScript.
pub fn content_mapper(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let command = quote(&strings(config.get("exec")));
    let inputs = file.commands([command]).into_iter();
    inputs.map(Input::production).collect()
}

pub fn uses_content_mapper(project: &Project) -> bool {
    let mapper = project.manifest.pointer("/typescript/contentMapper");
    mapper.is_some()
}
