//! Tools for commit messages and releases.

use serde_json::Value;

use super::{
    cosmiconfig, is_internal, items, module_or_package, values, ConfigFile, Input, Plugin,
};
use crate::{
    project::{
        path::{is_in_node_modules, join},
        resolve::installed_name,
    },
    value::strings,
};

/// See https://github.com/changesets/changesets/blob/main/docs/config-file-options.md.
pub const CHANGESETS: Plugin = Plugin {
    name: "changesets",
    enablers: &["@changesets/cli"],
    is_root_only: true,
    config: &[".changeset/config.json"],
    resolve_config: Some(|config, _| {
        let options = ["changelog", "commit"].into_iter();
        let options = options.filter_map(|key| strings(config.get(key)).first().copied());
        let schema = config.get("$schema").and_then(Value::as_str);
        let schema = schema.filter(|path| is_in_node_modules(path));
        let schema = schema.map(|path| Input::package(installed_name(path)));
        options.map(module_or_package).chain(schema).collect()
    }),
    ..super::PLUGIN
};

/// See https://github.com/commitizen/cz-cli.
pub const COMMITIZEN: Plugin = Plugin {
    name: "commitizen",
    enablers: &["commitizen"],
    is_root_only: true,
    manifest_key: Some("config.commitizen"),
    config: &[".czrc", ".cz.json", "package.json"],
    resolve_config: Some(|config, file| {
        let path = config.get("path").and_then(Value::as_str);
        let input = path.map(|path| module_or_package(path).within(file.project.dir));
        input.into_iter().collect()
    }),
    ..super::PLUGIN
};

/// See https://commitlint.js.org/reference/configuration.html.
pub const COMMITLINT: Plugin = Plugin {
    name: "commitlint",
    enablers: &["@commitlint/cli"],
    config: &[
        "package.{json,yaml}",
        cosmiconfig!("commitlint"),
        "{{.,.config/}commitlintrc,commitlint.config}.{cts,mts}",
    ],
    resolve_config: Some(resolve_commitlint),
    ..super::PLUGIN
};

fn resolve_commitlint(config: &Value, _: &ConfigFile) -> Vec<Input> {
    let extended = strings(config.get("extends")).into_iter();
    let extended = extended.map(|name| match is_internal(name) {
        true => Input::config("commitlint", name),
        false => Input::package(commitlint_name(name, "config")),
    });
    let mut inputs: Vec<Input> = extended.collect();
    let plugins = strings(config.get("plugins")).into_iter();
    inputs.extend(plugins.map(|name| Input::package(commitlint_name(name, "plugin"))));
    let preset = config.get("parserPreset");
    let modules = [
        config.get("formatter"),
        preset,
        preset.and_then(|preset| preset.get("path")),
    ];
    let modules = modules.into_iter().flatten().filter_map(Value::as_str);
    inputs.extend(modules.map(module_or_package));
    inputs
}

fn commitlint_name(name: &str, kind: &str) -> String {
    let full = format!("commitlint-{kind}");
    let prefix = format!("{full}-");
    match name.split_once('/') {
        _ if !name.starts_with('@') => match name.starts_with(&prefix) {
            true => name.to_string(),
            false => format!("{prefix}{name}"),
        },
        None => format!("{name}/{full}"),
        // Configurations have their whole name.
        Some((scope, id)) if kind == "plugin" && id != full && !id.starts_with(&prefix) => {
            format!("{scope}/{prefix}{id}")
        }
        Some(_) => name.to_string(),
    }
}

/// See https://github.com/release-it/release-it/blob/main/docs/configuration.md.
pub const RELEASE_IT: Plugin = Plugin {
    name: "release-it",
    enablers: &["release-it"],
    config: &[
        ".release-it.{json,jsonc,json5,js,mjs,cjs,ts,mts,cts,yml,yaml,toml}",
        "package.json",
    ],
    resolve_config: Some(|config, file| {
        let dir = file.project.dir;
        let plugins = config.get("plugins").and_then(Value::as_object);
        let plugins = plugins.into_iter().flat_map(|plugins| plugins.keys());
        let plugins = plugins.map(|name| module_or_package(name).within(dir));
        let hooks = values(config.get("hooks")).flat_map(|hook| strings(Some(hook)));
        let notes = ["/github/releaseNotes", "/gitlab/releaseNotes"].into_iter();
        let notes = notes.filter_map(|path| config.pointer(path)?.as_str());
        let scripts = file.commands_in(dir, hooks.chain(notes));
        plugins.chain(scripts).collect()
    }),
    ..super::PLUGIN
};

/// See https://semantic-release.gitbook.io/semantic-release/usage/configuration.
pub const SEMANTIC_RELEASE: Plugin = Plugin {
    name: "semantic-release",
    enablers: &["semantic-release"],
    is_root_only: true,
    manifest_key: Some("release"),
    config: &["package.json", cosmiconfig!("release")],
    resolve_config: Some(resolve_semantic_release),
    ..super::PLUGIN
};

const ANALYZER: &str = "@semantic-release/commit-analyzer";
const NOTES: &str = "@semantic-release/release-notes-generator";

/// These come with it.
const BUNDLED: &[&str] = &[
    ANALYZER,
    NOTES,
    "@semantic-release/github",
    "@semantic-release/npm",
    "conventional-changelog-angular",
];

/// The steps that `@semantic-release/exec` has a command for.
const STEPS: &[&str] = &[
    "verifyConditions",
    "analyzeCommits",
    "verifyRelease",
    "generateNotes",
    "prepare",
    "publish",
    "addChannel",
    "success",
    "fail",
];

fn resolve_semantic_release(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let dir = file.project.dir;
    let extended = strings(config.get("extends")).into_iter();
    let extended = extended.map(|name| match is_internal(name) {
        true => Input::config("semantic-release", name),
        false => Input::package(name),
    });
    let mut inputs: Vec<Input> = extended.collect();

    let plugins = items(config.get("plugins")).iter();
    let plugins = plugins.filter_map(|plugin| match plugin {
        Value::String(name) => Some((name.as_str(), None)),
        plugin => Some((plugin.get(0)?.as_str()?, plugin.get(1))),
    });
    let mut plugins: Vec<(&str, Option<&Value>)> = plugins.collect();
    for name in [ANALYZER, NOTES] {
        let is_used = name == ANALYZER || config.get("plugins").is_none();
        if is_used && !plugins.iter().any(|(other, _)| *other == name) {
            plugins.push((name, None));
        }
    }
    for (name, options) in plugins {
        // Options of the plugin count before those for all.
        let option = |key: &str| {
            let own = options.and_then(|options| options.get(key));
            own.or_else(|| config.get(key))?.as_str()
        };
        if !BUNDLED.contains(&name) {
            inputs.push(Input::module(name));
        }
        if name == "@semantic-release/exec" {
            let dir = option("execCwd").map_or(dir.to_string(), |path| join(dir, path));
            let commands = STEPS.iter().map(|step| option(&format!("{step}Cmd")));
            let commands: Vec<Option<&str>> = commands.collect();
            // It's for the steps without their own.
            let other = option("cmd").filter(|_| commands.contains(&None));
            let commands = commands.into_iter().chain([other]).flatten();
            inputs.extend(file.optional_commands_in(&dir, commands));
        }
        if name != ANALYZER && name != NOTES {
            continue;
        }
        if let Some(preset) = option("preset").filter(|preset| !preset.is_empty()) {
            let name = format!("conventional-changelog-{}", preset.to_lowercase());
            if !BUNDLED.contains(&name.as_str()) {
                inputs.push(Input::package(name));
            }
        } else if let Some(path) = option("config") {
            inputs.push(Input::module(path).within(dir));
        }
    }
    inputs
}
