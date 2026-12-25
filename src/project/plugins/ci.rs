//! Services that run commands for a repository.

use std::path::Path;

use regex::Regex;
use serde_json::Value;

use super::{text, ConfigFile, Input, Plugin};
use crate::{
    project::{
        inputs::Kind,
        path::{join, path_between, relative},
    },
    value::strings,
};

/// See https://docs.github.com/en/actions/reference/workflows-and-actions/metadata-syntax.
pub const GITHUB_ACTION: Plugin = Plugin {
    name: "github-action",
    enablers: &["@actions/core"],
    config: &["action.{yml,yaml}"],
    project: &["!dist/**", "!build/**"],
    resolve_config: Some(resolve_github),
    ..super::PLUGIN
};

/// See https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax.
pub const GITHUB_ACTIONS: Plugin = Plugin {
    name: "github-actions",
    is_enabled: Some(|project| {
        let files = std::fs::read_dir(join(project.dir, ".github/workflows"));
        let mut files = files.into_iter().flatten().flatten();
        files.any(|file| {
            let name = file.file_name();
            let extension = Path::new(&name).extension();
            extension.is_some_and(|extension| extension == "yml" || extension == "yaml")
        })
    }),
    is_root_only: true,
    config: &[
        ".github/workflows/*.{yml,yaml}",
        ".github/**/action.{yml,yaml}",
    ],
    resolve_config: Some(resolve_github),
    ..super::PLUGIN
};

fn resolve_github(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let mut inputs = Vec::new();
    find_jobs(config, &mut |job| {
        inputs.extend(find_in_job(job, config, file));
    });
    let runs = config.get("runs");
    let runs =
        runs.filter(|runs| text(runs, "using").is_some_and(|using| using.starts_with("node")));
    let scripts = ["pre", "main", "post"].into_iter();
    let scripts = scripts.filter_map(|key| text(runs?, key));
    inputs.extend(scripts.map(|path| super::file(join(file.dir(), path))));
    // Actions come with their output.
    let is_output = |input: &Input| {
        let dir = input.dir.as_deref().unwrap_or(file.dir());
        let path = join(dir, &input.name);
        let path = relative(file.project.dir, &path);
        input.kind == Kind::File
            && path.is_some_and(|path| path.starts_with("dist/") || path.starts_with("build/"))
    };
    if file.dir() == file.project.dir {
        inputs.retain(|input| !is_output(input));
    }
    inputs
}

/// The objects with `steps`, at any depth.
fn find_jobs<'v>(value: &'v Value, add: &mut dyn FnMut(&'v Value)) {
    if value.get("steps").is_some_and(Value::is_array) {
        add(value);
    }
    match value {
        Value::Object(map) => map.values().for_each(|value| find_jobs(value, add)),
        Value::Array(items) => items.iter().for_each(|value| find_jobs(value, add)),
        _ => {}
    }
}

fn find_in_job(job: &Value, config: &Value, file: &ConfigFile) -> Vec<Input> {
    const DIR: &str = "working-directory";
    let root = file.project.root;
    let steps = super::items(job.get("steps")).iter();
    let steps = steps.flat_map(|step| match step.get("parallel") {
        Some(Value::Array(steps)) => steps.as_slice(),
        _ => std::slice::from_ref(step),
    });
    let steps: Vec<&Value> = steps.collect();
    // The repository can be in a directory instead of the current one.
    let checkout = steps.iter().find_map(|step| {
        let is_checkout = text(step, "uses")?.starts_with("actions/checkout@");
        let options = step.get("with").filter(|_| is_checkout)?;
        let path = text(options, "path");
        path.filter(|_| options.get("repository").is_none())
    });
    let default = |value: &'_ Value| {
        let dir = value.pointer("/defaults/run/working-directory");
        dir.and_then(Value::as_str).map(String::from)
    };
    let job_dir = default(job).or_else(|| default(config));
    let action = Regex::new(ACTION_PATH).expect("the pattern is valid");
    let mut inputs = Vec::new();
    for step in steps {
        let Some(script) = text(step, "run") else {
            continue;
        };
        let step_dir = text(step, DIR).map(String::from).or(job_dir.clone());
        let dir = match (&step_dir, checkout) {
            (Some(dir), Some(checkout)) => {
                join(root, &path_between(&join("/", checkout), &join("/", dir)))
            }
            (Some(dir), None) => join(root, dir),
            (None, _) => root.to_string(),
        };
        let action_path = path_between(&dir, file.dir());
        let script = action.replace_all(script, regex::NoExpand(&action_path));
        let found = file.optional_commands_in(&dir, [&script]).into_iter();
        inputs.extend(found.map(|input| match checkout {
            Some(checkout) if step_dir.is_none() && input.kind == Kind::File => {
                let name = join("", &input.name);
                let name = relative(&join("", checkout), &name).map(String::from);
                Input {
                    name: name.unwrap_or_else(|| input.name.clone()),
                    ..input
                }
            }
            _ => input,
        }));
    }
    inputs
}

const ACTION_PATH: &str =
    r"\$\{\{\s*github\.action_path\s*\}\}|\$\{GITHUB_ACTION_PATH\}|\$GITHUB_ACTION_PATH\b";

/// See https://docs.travis-ci.com/user/job-lifecycle.
pub const TRAVIS: Plugin = Plugin {
    name: "travis",
    is_enabled: Some(|project| project.has(".travis.yml")),
    is_root_only: true,
    config: &[".travis.yml"],
    resolve_config: Some(|config, file| {
        let phases = [
            "before_install",
            "install",
            "before_script",
            "script",
            "after_script",
            "after_success",
            "after_failure",
            "before_deploy",
            "after_deploy",
        ];
        let scripts = phases.into_iter().flat_map(|key| strings(config.get(key)));
        file.optional_commands_in(file.project.dir, scripts)
    }),
    ..super::PLUGIN
};
