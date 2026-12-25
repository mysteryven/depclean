//! See https://angular.dev/reference/configs/workspace-config.

use serde_json::{Map, Value};

use super::{file, items, text, values, ConfigFile, Input, Plugin};
use crate::{project::path::is_in_node_modules, value::strings};

pub const PLUGIN: Plugin = Plugin {
    name: "angular",
    enablers: &["@angular/cli"],
    config: &["angular.json"],
    resolve_config: Some(|config, file| {
        let targets = values(config.get("projects")).flat_map(|project| {
            let targets = project.get("architect").or_else(|| project.get("targets"));
            targets.and_then(Value::as_object).into_iter().flatten()
        });
        let inputs = targets.flat_map(|(name, target)| find_in_target(name, target, file));
        inputs.collect()
    }),
    ..super::PLUGIN
};

fn find_in_target(name: &str, target: &Value, file: &ConfigFile) -> Vec<Input> {
    let mut inputs = Vec::new();
    let options = target.get("options").unwrap_or(&Value::Null);
    let builder = text(target, "builder").unwrap_or_default();
    let (package, builder) = builder.split_once(':').unwrap_or((builder, ""));
    if !package.is_empty() {
        inputs.push(Input::package(package));
    }
    inputs.extend(text(options, "tsConfig").map(|path| Input::config("typescript", path)));
    inputs.extend(find_entries(name, target, file.project.dir));
    let is_own = matches!(package, "@angular-devkit/build-angular" | "@angular/build");
    if is_own && builder == "unit-test" {
        let runner = text(options, "runner");
        if runner.is_none_or(|runner| runner == "vitest")
            && items(options.get("browsers")).is_empty()
        {
            inputs.extend(["happy-dom", "jsdom"].map(|name| Input::package(name).optional(true)));
        }
    }
    if is_own && builder == "karma" && !options.is_null() {
        match options.get("include") {
            Some(patterns) => inputs.extend(strings(Some(patterns)).into_iter().map(Input::entry)),
            None => inputs.push(Input::entry("**/*.spec.ts")),
        }
        let excluded = strings(options.get("exclude")).into_iter();
        inputs.extend(excluded.map(|pattern| Input::entry(format!("!{pattern}"))));
        match text(options, "karmaConfig") {
            Some(path) => inputs.push(Input::config("karma", path)),
            None => inputs.extend(KARMA.iter().map(|name| Input::package(*name))),
        }
    }
    inputs
}

/// What it uses without a configuration for Karma.
const KARMA: &[&str] = &[
    "jasmine-core",
    "karma-jasmine",
    "karma-chrome-launcher",
    "karma-jasmine-html-reporter",
    "karma-coverage",
];

const OPTIONS: &[&str] = &[
    "main",
    "scripts",
    "styles",
    "assets",
    "polyfills",
    "fileReplacements",
    "browser",
    "server",
    "ssr",
    "providersFile",
    "setupFiles",
];

/// The files that the options of a target name, in `dir`.
pub fn find_entries(name: &str, target: &Value, dir: &str) -> Vec<Input> {
    let is_build = name == "build";
    let mut inputs = Vec::new();
    let configurations = target.get("configurations").and_then(Value::as_object);
    for (name, options) in configurations.into_iter().flatten() {
        for option in OPTIONS {
            let is_production = is_build && name == "production";
            inputs.extend(find_in_option(option, options, dir, is_production));
        }
    }
    let production = configurations.and_then(|map: &Map<String, Value>| map.get("production"));
    let options = target.get("options").unwrap_or(&Value::Null);
    for option in OPTIONS {
        let is_replaced = production.is_some_and(|options| !paths(option, options).is_empty());
        inputs.extend(find_in_option(
            option,
            options,
            dir,
            is_build && !is_replaced,
        ));
    }
    inputs
}

fn find_in_option(option: &str, options: &Value, dir: &str, is_production: bool) -> Vec<Input> {
    let inputs = paths(option, options).into_iter().map(|path| {
        let input = match option {
            "polyfills" => Input::module(path),
            "assets" => Input::package(path.replace('\\', "/")),
            _ => file(path),
        };
        Input {
            is_production,
            ..input.within(dir)
        }
    });
    inputs.collect()
}

fn paths<'v>(option: &str, options: &'v Value) -> Vec<&'v str> {
    let Some(value) = options.get(option) else {
        return Vec::new();
    };
    let items = value
        .as_array()
        .map_or(std::slice::from_ref(value), Vec::as_slice);
    let paths = items.iter().filter_map(|item| match option {
        "assets" => text(item, "input").filter(|path| is_in_node_modules(&path.replace('\\', "/"))),
        "fileReplacements" => text(item, "with").or_else(|| text(item, "replaceWith")),
        "ssr" => text(item, "entry"),
        "scripts" | "styles" if item.is_object() => text(item, "input"),
        _ => item.as_str().filter(|path| !path.is_empty()),
    });
    paths.collect()
}
