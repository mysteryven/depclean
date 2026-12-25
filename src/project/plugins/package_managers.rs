use serde_json::Value;

use super::{file, items, text, values, Input, Plugin};
use crate::package::keys;

/// See https://pnpm.io/settings.
pub const PNPM: Plugin = Plugin {
    name: "pnpm",
    is_enabled: Some(|project| {
        is_manager(project.manifest, "pnpm@")
            || project.has("pnpm-lock.yaml")
            || project.has("pnpm-workspace.yaml")
    }),
    is_root_only: true,
    config: &["package.json", "pnpm-workspace.yaml", ".pnpmfile.{cjs,mjs}"],
    resolve_config: Some(|config, _| find_extensions(config)),
    ..super::PLUGIN
};

/// See https://yarnpkg.com/configuration/yarnrc.
pub const YARN: Plugin = Plugin {
    name: "yarn",
    is_enabled: Some(|project| is_manager(project.manifest, "yarn@") || project.has("yarn.lock")),
    is_root_only: true,
    config: &[".yarnrc.yml", "yarn.config.cjs"],
    resolve_config: Some(|config, _| {
        let plugins = items(config.get("plugins")).iter();
        let plugins = plugins.filter_map(|plugin| plugin.as_str().or_else(|| text(plugin, "path")));
        let files = plugins.chain(text(config, "yarnPath")).map(file);
        files.chain(find_extensions(config)).collect()
    }),
    ..super::PLUGIN
};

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
