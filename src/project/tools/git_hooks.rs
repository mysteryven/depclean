//! Tools that run commands when Git does something.

use serde_json::Value;

use super::{lists, table::find, values, ConfigFile, Input, Project};
use crate::{path::join, value::strings};

/// See https://github.com/tarmolov/git-hooks-js.
pub fn git_hooks_defaults(_: &Project) -> Vec<Input> {
    vec![Input::package("git-hooks")]
}

/// See https://typicode.github.io/husky.
pub fn husky(config: &Value, file: &ConfigFile) -> Vec<Input> {
    match config.get("hooks") {
        Some(hooks) if !file.project.is_production => {
            let hooks = values(Some(hooks)).filter_map(Value::as_str);
            let mut inputs = file.commands(hooks);
            inputs.push(Input::package("husky"));
            inputs
        }
        _ => Vec::new(),
    }
}

/// Git only runs the scripts in `.husky` because of Husky.
pub fn husky_hook(script: &str, file: &ConfigFile) -> Vec<Input> {
    let mut inputs = resolve_hook(script, file);
    if !file.project.is_production {
        inputs.push(Input::package("husky"));
    }
    inputs
}

/// A script of a hook, which doesn't replace the modules that are hooks.
pub fn git_hook(script: &str, file: &ConfigFile) -> Vec<Input> {
    let mut inputs = resolve_hook(script, file);
    inputs.push(Input::entry(find("git-hooks").entry[0]));
    inputs
}

/// Git runs hooks from the root of the repository.
pub fn resolve_hook(script: &str, file: &ConfigFile) -> Vec<Input> {
    let scripts = (!file.project.is_production).then_some(script);
    file.optional_commands_in(file.project.dir, scripts)
}

pub const LEFTHOOK_NAMES: &[&str] = &["lefthook", "@arkweid/lefthook", "@evilmartians/lefthook"];

pub fn resolve_lefthook(config: &Value, file: &ConfigFile) -> Vec<Input> {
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
pub fn nano_staged(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let commands = values(Some(config)).flat_map(|commands| strings(Some(commands)));
    file.commands(commands.filter(|_| !file.project.is_production))
}

pub const PRE_COMMIT_NAMES: &[&str] = &["pre-commit", "@fastify/pre-commit"];

/// See https://github.com/fastify/pre-commit.
pub fn pre_commit_defaults(project: &Project) -> Vec<Input> {
    let names = PRE_COMMIT_NAMES.iter();
    let names = names.filter(|name| project.is_listed(name));
    names.map(|name| Input::package(*name)).collect()
}

/// See https://github.com/toplenboren/simple-git-hooks.
pub fn simple_git_hooks(config: &Value, file: &ConfigFile) -> Vec<Input> {
    if file.project.is_production {
        return Vec::new();
    }
    let hooks = values(Some(config)).filter_map(Value::as_str);
    let mut inputs = file.commands(hooks);
    inputs.push(Input::package("simple-git-hooks"));
    inputs
}

/// See https://github.com/yyx990803/yorkie.
pub fn yorkie(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let hooks = values(Some(config)).flat_map(|hook| strings(Some(hook)));
    let mut inputs = file.commands(hooks);
    inputs.push(Input::package("yorkie"));
    inputs
}
