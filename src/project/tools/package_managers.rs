use serde_json::Value;

use super::{file, items, text, values, ConfigFile, Input, Project};
use crate::package::keys;

/// See https://pnpm.io/settings.
pub fn pnpm(config: &Value, _: &ConfigFile) -> Vec<Input> {
    find_extensions(config)
}

pub fn uses_pnpm(project: &Project) -> bool {
    is_manager(project.manifest, "pnpm@")
        || project.has("pnpm-lock.yaml")
        || project.has("pnpm-workspace.yaml")
}

/// See https://yarnpkg.com/configuration/yarnrc.
pub fn yarn(config: &Value, _: &ConfigFile) -> Vec<Input> {
    let plugins = items(config.get("plugins")).iter();
    let plugins = plugins.filter_map(|plugin| plugin.as_str().or_else(|| text(plugin, "path")));
    let files = plugins.chain(text(config, "yarnPath")).map(file);
    files.chain(find_extensions(config)).collect()
}

pub fn uses_yarn(project: &Project) -> bool {
    is_manager(project.manifest, "yarn@") || project.has("yarn.lock")
}

fn is_manager(manifest: &Value, start: &str) -> bool {
    text(manifest, "packageManager").is_some_and(|manager| manager.starts_with(start))
}

/// The packages that other ones are told to need.
fn find_extensions(config: &Value) -> Vec<Input> {
    let extensions = values(config.get("packageExtensions"));
    let names = extensions.flat_map(|extension| keys(extension, "peerDependencies"));
    names
        .map(|name| Input::package(name).optional(true))
        .collect()
}
