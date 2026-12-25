//! Tools that run commands when Git does something.

use serde_json::Value;

use super::{lists, values, ConfigFile, Input, Plugin};
use crate::{project::path::join, value::strings};

/// See https://github.com/tarmolov/git-hooks-js.
pub const GIT_HOOKS: Plugin = Plugin {
    name: "git-hooks",
    enablers: &["git-hooks"],
    is_root_only: true,
    config: &[".githooks/*/{!(*.*),*.sh}"],
    entry: GIT_HOOK_MODULES,
    resolve_text: Some(resolve_hook),
    // It installs itself, so nothing names it.
    resolve: Some(|_| vec![Input::package("git-hooks")]),
    ..super::PLUGIN
};

const GIT_HOOK_MODULES: &[&str] = &[".githooks/*/*.?(c|m)[jt]s"];

/// See https://typicode.github.io/husky.
pub const HUSKY: Plugin = Plugin {
    name: "husky",
    enablers: &["husky"],
    is_root_only: true,
    config: &[
        ".husky/{prepare-commit-msg,commit-msg}",
        ".husky/pre-{applypatch,commit,merge-commit,push,rebase,receive}",
        ".husky/post-{checkout,commit,merge,rewrite}",
        "package.json",
    ],
    resolve_config: Some(|config, file| match config.get("hooks") {
        Some(hooks) if !file.project.is_production => {
            let hooks = values(Some(hooks)).filter_map(Value::as_str);
            let mut inputs = file.commands(hooks);
            inputs.push(Input::package("husky"));
            inputs
        }
        _ => Vec::new(),
    }),
    resolve_text: Some(resolve_hook),
    ..super::PLUGIN
};

/// Git runs hooks from the root of the repository.
fn resolve_hook(script: &str, file: &ConfigFile) -> Vec<Input> {
    let scripts = (!file.project.is_production).then_some(script);
    file.optional_commands_in(file.project.dir, scripts)
}

const LEFTHOOK_NAMES: &[&str] = &["lefthook", "@arkweid/lefthook", "@evilmartians/lefthook"];

/// See https://lefthook.dev/configuration.
pub const LEFTHOOK: Plugin = Plugin {
    name: "lefthook",
    enablers: LEFTHOOK_NAMES,
    config: &["{,.,.config/}lefthook{,-local}.{yml,yaml,json,jsonc,toml}"],
    resolve_config: Some(resolve_lefthook),
    ..super::PLUGIN
};

fn resolve_lefthook(config: &Value, file: &ConfigFile) -> Vec<Input> {
    if file.project.is_production {
        return Vec::new();
    }
    // Only the hooks that it writes to `.git` name it.
    let names = LEFTHOOK_NAMES.iter();
    let names = names.filter(|name| lists(file.project.manifest, name));
    let mut inputs: Vec<Input> = names.map(|name| Input::package(*name)).collect();
    find_commands(config, file.project.dir, file, &mut inputs);

    let source_dir = config.get("source_dir").and_then(Value::as_str);
    let source_dir = source_dir.unwrap_or(".lefthook");
    let mut scripts = Vec::new();
    for (hook, config) in config.as_object().into_iter().flatten() {
        let dir = join(source_dir, hook);
        find_scripts(config, &mut |name, options| {
            if let Some(runner) = options.get("runner").and_then(Value::as_str) {
                scripts.push(format!("{runner} {}", join(&dir, name)));
            }
        });
    }
    inputs.extend(file.optional_commands_in(file.project.dir, scripts));
    inputs
}

/// The commands at any depth, which run in the closest `root`.
fn find_commands(value: &Value, dir: &str, file: &ConfigFile, inputs: &mut Vec<Input>) {
    let root = value.get("root").and_then(Value::as_str);
    let root = root.filter(|root| !root.is_empty());
    let dir = root.map_or(dir.to_string(), |root| join(file.project.root, root));
    if let Some(command) = value.get("run").and_then(Value::as_str) {
        let commands = file.optional_commands_in(&dir, [command]).into_iter();
        inputs.extend(commands);
    }
    for value in children(value) {
        find_commands(value, &dir, file, inputs);
    }
}

/// The scripts at any depth, with their options.
fn find_scripts<'v>(value: &'v Value, add: &mut dyn FnMut(&'v str, &'v Value)) {
    let scripts = value.get("scripts").and_then(Value::as_object);
    for (name, options) in scripts.into_iter().flatten() {
        add(name, options);
    }
    if let Some(name) = value.get("script").and_then(Value::as_str) {
        add(name, value);
    }
    for value in children(value) {
        find_scripts(value, add);
    }
}

fn children(value: &Value) -> Vec<&Value> {
    match value {
        Value::Array(items) => items.iter().collect(),
        value => values(Some(value)).collect(),
    }
}

/// See https://github.com/usmanyunusov/nano-staged#configuration.
pub const NANO_STAGED: Plugin = Plugin {
    name: "nano-staged",
    enablers: &["nano-staged"],
    config: &[
        "package.json",
        "{.,}nano-staged.{js,cjs,mjs,json}",
        ".nanostagedrc",
    ],
    resolve_config: Some(|config, file| {
        let commands = values(Some(config)).flat_map(|commands| strings(Some(commands)));
        file.commands(commands.filter(|_| !file.project.is_production))
    }),
    ..super::PLUGIN
};

const PRE_COMMIT_NAMES: &[&str] = &["pre-commit", "@fastify/pre-commit"];

/// See https://github.com/fastify/pre-commit.
pub const PRE_COMMIT: Plugin = Plugin {
    name: "pre-commit",
    enablers: PRE_COMMIT_NAMES,
    is_root_only: true,
    resolve: Some(|project| {
        let names = PRE_COMMIT_NAMES.iter();
        let names = names.filter(|name| project.is_listed(name));
        names.map(|name| Input::package(*name)).collect()
    }),
    ..super::PLUGIN
};

/// See https://github.com/toplenboren/simple-git-hooks.
pub const SIMPLE_GIT_HOOKS: Plugin = Plugin {
    name: "simple-git-hooks",
    enablers: &["simple-git-hooks"],
    config: &["{.,}simple-git-hooks.{js,cjs,mjs,json}", "package.json"],
    resolve_config: Some(|config, file| {
        if file.project.is_production {
            return Vec::new();
        }
        let hooks = values(Some(config)).filter_map(Value::as_str);
        let mut inputs = file.commands(hooks);
        inputs.push(Input::package("simple-git-hooks"));
        inputs
    }),
    ..super::PLUGIN
};

/// See https://github.com/yyx990803/yorkie.
pub const YORKIE: Plugin = Plugin {
    name: "yorkie",
    enablers: &["yorkie"],
    manifest_key: Some("gitHooks"),
    config: &["package.json"],
    resolve_config: Some(|config, file| {
        let hooks = values(Some(config)).flat_map(|hook| strings(Some(hook)));
        let mut inputs = file.commands(hooks);
        inputs.push(Input::package("yorkie"));
        inputs
    }),
    ..super::PLUGIN
};
