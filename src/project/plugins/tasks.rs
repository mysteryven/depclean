//! Tools that run tasks, mostly for many packages.

use std::path::Path;

use serde_json::Value;

use super::{
    angular, file, module_or_package, quote, text, values, ConfigFile, Input, Plugin, Project,
};
use crate::{
    project::{
        inputs::Kind,
        path::{dirname, join, path_between},
    },
    value::{self, strings},
};

/// See https://mise.jdx.dev/tasks/task-configuration.html.
pub const MISE: Plugin = Plugin {
    name: "mise",
    is_enabled: Some(|project| project.has("mise.toml") || project.has(".mise.toml")),
    is_root_only: true,
    config: &[
        "{mise,.mise}{,.*}.toml",
        "{mise,.mise}/config{,.*}.toml",
        ".config/mise{,.*}.toml",
        ".config/mise/config{,.*}.toml",
        ".config/mise/mise{,.local}.toml",
        "{mise,.mise,.config/mise}/conf.d/[!.]*.toml",
    ],
    resolve_config: Some(|config, file| {
        let default = config.pointer("/task_config/dir").and_then(Value::as_str);
        let has_template = |script: &&str| script.contains("{{") || script.contains("{%");
        let mut inputs = Vec::new();
        for task in values(config.get("tasks")) {
            let template = text(task, "extends");
            let template = template.and_then(|name| config.get("task_templates")?.get(name));
            let is_set = |value: &&Value| value.as_array().is_none_or(|items| !items.is_empty());
            let find = |key: &str| {
                let own = task.get(key).filter(is_set);
                own.or_else(|| template?.get(key))
            };
            let dir = find("dir").and_then(Value::as_str).or(default);
            let dir = dir.unwrap_or(".").replace("{{config_root}}", ".");
            let dir = dir.replace("{{ config_root }}", ".");
            if has_template(&dir.as_str()) || dir.starts_with('~') || dir.contains('$') {
                continue;
            }
            // A task can be just what it runs.
            let mut scripts = strings(Some(task));
            scripts.extend(strings(find("run")));
            scripts.extend(strings(find("run_windows")));
            scripts.retain(|script| !has_template(script));
            let dir = join(file.project.dir, &dir);
            inputs.extend(file.optional_commands_in(&dir, scripts));
        }
        inputs
    }),
    ..super::PLUGIN
};

/// See https://moonrepo.dev/docs/config/tasks.
pub const MOONREPO: Plugin = Plugin {
    name: "moonrepo",
    enablers: &["@moonrepo/cli"],
    is_root_only: true,
    config: &["moon.yml", ".moon/tasks.yml", ".moon/tasks/*.yml"],
    resolve_config: Some(|config, file| {
        let to_command = |value: &Value| match value {
            Value::Array(_) => quote(&strings(Some(value))),
            value => value.as_str().unwrap_or_default().to_string(),
        };
        let scripts = values(config.get("tasks")).filter_map(|task| {
            let script = text(task, "script").map(String::from).or_else(|| {
                let args = task.get("args").map(to_command).unwrap_or_default();
                Some(format!("{} {args}", to_command(task.get("command")?)))
            })?;
            let script = script.replace("$workspaceRoot", ".");
            Some(script.replace("$projectRoot", "."))
        });
        file.commands_in(file.project.dir, scripts)
    }),
    ..super::PLUGIN
};

/// See https://nx.dev/reference/project-configuration.
pub const NX: Plugin = Plugin {
    name: "nx",
    enablers: &["nx", "@nrwl/*", "@nx/*"],
    config: &[
        "nx.json",
        "project.json",
        "{apps,libs}/**/project.json",
        "package.json",
    ],
    resolve_config: Some(|config, file| match file.name() {
        "nx.json" => resolve_nx(config),
        _ => resolve_nx_project(config, file),
    }),
    resolve: Some(find_generators),
    ..super::PLUGIN
};

fn before(name: &str, end: char) -> &str {
    name.split(end).next().unwrap_or(name)
}

fn resolve_nx(config: &Value) -> Vec<Input> {
    let names = |key: &str| {
        let map = config.get(key).and_then(Value::as_object);
        map.into_iter().flat_map(|map| map.keys())
    };
    // The others are names of targets.
    let targets =
        names("targetDefaults").filter(|name| name.starts_with('@') && name.contains(':'));
    let used = targets.chain(names("generators"));
    let used = used.map(|name| Input::package(before(name, ':')));
    let plugins = super::items(config.get("plugins")).iter();
    let plugins = plugins.filter_map(|plugin| plugin.as_str().or_else(|| text(plugin, "plugin")));
    used.chain(plugins.map(module_or_package)).collect()
}

fn resolve_nx_project(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let root = file.project.root;
    let expand = |path: &str| {
        let path = path.replace("{projectRoot}", file.dir());
        path.replace("{workspaceRoot}", root)
    };
    let mut inputs = Vec::new();
    let targets = config.get("targets").and_then(Value::as_object);
    for (name, target) in targets.into_iter().flatten() {
        let options = target.get("options").unwrap_or(&Value::Null);
        let executor = text(target, "executor").unwrap_or_default();
        let package = before(executor, ':');
        if !executor.starts_with('.') && !package.is_empty() {
            inputs.push(Input::package(package));
        }
        let command = text(target, "command");
        if command.is_some() || executor == "nx:run-commands" {
            let commands = match command.or_else(|| text(options, "command")) {
                Some(command) => vec![command],
                None => {
                    let commands = super::items(options.get("commands")).iter();
                    let commands =
                        commands.map(|item| item.as_str().or_else(|| text(item, "command")));
                    commands.flatten().collect()
                }
            };
            let dir = text(options, "cwd").map(|dir| join(root, &expand(dir)));
            let dir = dir.unwrap_or_else(|| file.project.dir.to_string());
            // The path of the repository can have spaces.
            let commands = commands.into_iter().map(|command| {
                let command = command.replace("{projectRoot}", &path_between(&dir, file.dir()));
                command.replace("{workspaceRoot}", &path_between(&dir, root))
            });
            inputs.extend(file.commands_in(&dir, commands));
        }
        for (option, plugin) in NX_OPTIONS {
            let path = text(options, option);
            let input = path.map(|path| Input::config(plugin, expand(path)).within(root));
            inputs.extend(input);
        }
        if NX_ANGULAR.contains(&package) {
            let entries = angular::find_entries(name, target, root).into_iter();
            inputs.extend(entries.map(|input| Input {
                name: expand(&input.name),
                ..input
            }));
        }
    }
    inputs
}

/// Options with the configuration of another tool.
const NX_OPTIONS: [(&str, &str); 6] = [
    ("eslintConfig", "eslint"),
    ("jestConfig", "jest"),
    ("karmaConfig", "karma"),
    ("tsConfig", "typescript"),
    ("vitestConfig", "vitest"),
    ("webpackConfig", "webpack"),
];

const NX_ANGULAR: &[&str] = &[
    "@angular-devkit/build-angular",
    "@angular/build",
    "@nrwl/angular",
    "@nx/angular",
];

/// The generators, executors and migrations that the package has for others.
fn find_generators(project: &Project) -> Vec<Input> {
    let find = |paths: &[&str]| {
        let mut paths = paths.iter();
        let path = paths.find_map(|path| project.manifest.pointer(path)?.as_str())?;
        let path = join(project.dir, path);
        let source = std::fs::read_to_string(&path).ok()?;
        Some((path, value::parse_json(&source)?))
    };
    let generators = find(&["/generators", "/schematics"]);
    let executors = find(&["/executors", "/builders"]);
    let migrations = find(&[
        "/migrations",
        "/nx-migrations/migrations",
        "/nx-migrations",
        "/ng-update/migrations",
        "/ng-update",
    ]);

    let mut inputs = Vec::new();
    if let Some((_, collection)) = &generators {
        let extended = strings(collection.get("extends")).into_iter();
        let extended = extended.filter(|name| !name.ends_with(".json"));
        inputs.extend(extended.map(|name| Input::package(name).production()));
    }
    let found = [
        (generators, ["generators", "schematics"]),
        (executors, ["executors", "builders"]),
        (migrations, ["generators", "schematics"]),
    ];
    for (collection, keys) in found {
        let Some((path, collection)) = collection else {
            continue;
        };
        let entries = keys.into_iter().flat_map(|key| values(collection.get(key)));
        for entry in entries {
            let implementation = text(entry, "implementation").or_else(|| text(entry, "factory"));
            let others = ["batchImplementation", "hasher"].map(|key| text(entry, key));
            let paths = [implementation].into_iter().chain(others).flatten();
            inputs.extend(paths.map(|name| {
                let input = file(before(name, '#')).within(dirname(&path));
                input.production()
            }));
        }
    }
    inputs
}

const TASKFILES: &[&str] = &["{T,t}askfile{,.dist}.{yml,yaml}"];

/// See https://taskfile.dev/docs/reference/schema.
pub const TASKFILE: Plugin = Plugin {
    name: "taskfile",
    is_enabled: Some(|project| {
        let names = crate::project::glob::expand(TASKFILES[0]);
        names
            .iter()
            .any(|name| Path::new(&join(project.dir, name)).is_file())
    }),
    is_root_only: true,
    config: TASKFILES,
    resolve_config: Some(|config, file| {
        let included = values(config.get("includes"));
        let included = included.filter_map(|item| item.as_str().or_else(|| text(item, "taskfile")));
        let included = included.map(|path| Input::config("taskfile", path));
        let mut scripts = Vec::new();
        for task in values(config.get("tasks")) {
            scripts.extend(strings(Some(task)));
            scripts.extend(text(task, "cmd"));
            scripts.extend(strings(task.get("cmds")));
            for command in super::items(task.get("cmds")) {
                scripts.extend(text(command, "cmd"));
                scripts.extend(text(command, "defer"));
                scripts.extend(
                    command
                        .get("defer")
                        .and_then(|command| text(command, "cmd")),
                );
            }
        }
        let commands = file.optional_commands_in(file.dir(), scripts).into_iter();
        let commands = commands.map(|input| match input.kind {
            Kind::Glob if input.dir.as_deref() == Some(file.dir()) => {
                input.within(file.project.dir)
            }
            _ => input,
        });
        included.chain(commands).collect()
    }),
    ..super::PLUGIN
};

/// See https://turborepo.com/docs/guides/generating-code.
pub const TURBO: Plugin = Plugin {
    name: "turbo",
    enablers: &["turbo", "@turbo/gen"],
    entry: &["turbo/generators/config.{ts,js,cjs,mts,mjs}"],
    resolve: Some(|project| {
        let is_root = project.dir == project.root;
        let plop = is_root.then(|| Input::entry("plopfile.{ts,js,cjs,mts,mjs}"));
        plop.into_iter().collect()
    }),
    ..super::PLUGIN
};

/// See https://github.com/google/wireit.
pub const WIREIT: Plugin = Plugin {
    name: "wireit",
    enablers: &["wireit"],
    config: &["package.json"],
    resolve_config: Some(|config, file| {
        file.commands(values(Some(config)).filter_map(|script| text(script, "command")))
    }),
    ..super::PLUGIN
};
