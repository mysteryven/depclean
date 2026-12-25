//! See https://prettier.io/docs/configuration.

use serde_json::Value;

use super::{is_internal, ConfigFile, Input, Plugin};
use crate::{project::path::extension, value::strings};

pub const PLUGIN: Plugin = Plugin {
    name: "prettier",
    enablers: &["prettier"],
    config: &[
        ".prettierrc",
        ".prettierrc.{json,js,cjs,mjs,ts,cts,mts,yml,yaml,toml,json5}",
        "prettier.config.{js,cjs,mjs,ts,cts,mts}",
        "package.{json,yaml}",
    ],
    resolve_config: Some(resolve),
    ..super::PLUGIN
};

fn resolve(config: &Value, file: &ConfigFile) -> Vec<Input> {
    if let Some(shared) = config.as_str() {
        return vec![Input::module(shared), Input::config("prettier", shared)];
    }
    let overrides = config.get("overrides").and_then(Value::as_array);
    let overrides = overrides.into_iter().flatten();
    let options = overrides.filter_map(|item| item.get("options"));
    let plugins = [config].into_iter().chain(options);
    let plugins = plugins.flat_map(|options| match options.get("plugins") {
        Some(plugins @ Value::Array(_)) => strings(Some(plugins)),
        _ => Vec::new(),
    });
    // These can have names that aren't packages.
    let is_unknown = matches!(extension(file.path), "" | ".yml" | ".yaml" | ".toml");
    let inputs = plugins.map(|plugin| match is_internal(plugin) {
        true => Input::module(plugin),
        false => Input::package(plugin).optional(is_unknown),
    });
    inputs.collect()
}
