//! See https://jestjs.io/docs/configuration.

use std::path::Path;

use serde_json::{Map, Value};

use super::{babel, is_internal, names, ConfigFile, Input, Plugin};
use crate::{
    project::{
        path::{dirname, extension, is_in_node_modules, join},
        resolve::package_of,
    },
    value::{self, strings},
};

const CONFIG: &str = "jest.config.{js,ts,mjs,mts,cjs,cts,json}";
const MOCKS: &str = "**/__mocks__/**/*.[jt]s?(x)";
const ENTRY: &[&str] = &[
    "**/__tests__/**/*.?(c|m)[jt]s?(x)",
    "**/?(*.)+(spec|test).?(c|m)[jt]s?(x)",
    MOCKS,
];
const ROOT: &str = "<rootDir>";

pub const PLUGIN: Plugin = Plugin {
    name: "jest",
    enablers: &["jest"],
    is_enabled: Some(|project| {
        let name = project.manifest.get("name").and_then(Value::as_str);
        name.is_some_and(|name| name.starts_with("jest-presets"))
    }),
    config: &[CONFIG, "package.json"],
    entry: ENTRY,
    resolve_config: Some(resolve),
    ..super::PLUGIN
};

fn resolve(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let Some(config) = config.as_object() else {
        return Vec::new();
    };
    let root = text(config, "rootDir").unwrap_or(file.dir());
    let root = join(file.dir(), root);
    let tests = config.get("testMatch").filter(|tests| !tests.is_null());
    let mut inputs: Vec<Input> = match tests {
        Some(tests) => {
            let tests = strings(Some(tests)).into_iter();
            let tests = tests.map(|pattern| Input::entry(in_root(pattern, &root)));
            let has_mocks = !file.project.has_entry("jest");
            tests
                .chain(has_mocks.then(|| Input::entry(MOCKS)))
                .collect()
        }
        None => ENTRY.iter().map(|pattern| Input::entry(*pattern)).collect(),
    };
    let found = find_dependencies(config.clone(), &root, file).into_iter();
    inputs.extend(found.map(|input| Input {
        name: join("", &in_root(&input.name, &root)),
        ..input
    }));
    inputs
}

fn text<'c>(config: &'c Map<String, Value>, key: &str) -> Option<&'c str> {
    let text = config.get(key)?.as_str()?;
    (!text.is_empty()).then_some(text)
}

fn in_root(name: &str, root: &str) -> String {
    name.replacen(ROOT, root, 1)
}

/// Adds what the preset at a path has.
fn with_preset(config: Map<String, Value>, dir: &str, depth: usize) -> Map<String, Value> {
    let preset = text(&config, "preset").filter(|preset| is_internal(preset) && depth > 0);
    let Some(path) = preset.map(|preset| join(dir, preset)) else {
        return config;
    };
    let source = std::fs::read_to_string(&path).unwrap_or_default();
    let mut presets = value::parse_variants(Path::new(&path), &source, dir).into_iter();
    match presets.next() {
        Some(Value::Object(preset)) => {
            let mut combined = with_preset(preset, dirname(&path), depth - 1);
            combined.extend(config);
            combined
        }
        _ => config,
    }
}

fn find_dependencies(config: Map<String, Value>, root: &str, file: &ConfigFile) -> Vec<Input> {
    let config = with_preset(config, root, 8);
    let list = |key: &str| strings(config.get(key));
    let first = |key: &str| match config.get(key) {
        Some(Value::Array(items)) => items.first()?.as_str(),
        _ => text(&config, key),
    };
    let module = |name: &str| Input::module(name);
    let prefixed = |prefix: &str, name: &str| module(&with_prefix(prefix, name, root));
    let values = |key: &str| {
        let map = config.get(key).and_then(Value::as_object);
        map.into_iter().flat_map(|map| map.values())
    };

    let mut inputs = Vec::new();
    if let Some(preset) = text(&config, "preset") {
        inputs.push(module(&match is_internal(preset) {
            true => join(root, preset),
            false => join(preset, "jest-preset"),
        }));
    }
    for project in config
        .get("projects")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        match project {
            Value::String(project) => inputs.extend(find_projects(project, root, file)),
            Value::Object(project) => inputs.extend(resolve_project(project, file)),
            _ => {}
        }
    }
    inputs.extend(first("runner").map(|name| prefixed("jest-runner-", name)));
    inputs.extend(
        text(&config, "runtime")
            .filter(|name| *name != "jest-circus")
            .map(module),
    );
    match text(&config, "testRunner") {
        None | Some("circus" | "jest-circus" | "jest-circus/runner") => {}
        Some("jasmine2") => inputs.push(module("jest-jasmine2")),
        Some(name) => inputs.push(module(name)),
    }
    match text(&config, "testEnvironment") {
        None => {}
        Some("node") => inputs.push(Input::package("jest-environment-node").optional(true)),
        Some("jsdom") => inputs.push(Input::package("jest-environment-jsdom")),
        Some(name) => inputs.push(prefixed("jest-environment-", name)),
    }
    inputs.extend(
        find_reporters(&config, file.project.root)
            .iter()
            .map(|name| module(name)),
    );
    let watchers = names(config.get("watchPlugins")).into_iter();
    inputs.extend(watchers.map(|name| prefixed("jest-watch-", name)));
    let setup = list("setupFiles")
        .into_iter()
        .chain(list("setupFilesAfterEnv"));
    inputs.extend(setup.map(|name| match is_internal(name) {
        true => module(&join(root, name)),
        false => module(name),
    }));
    for transformer in values("transform") {
        inputs.extend(find_transformer(transformer, file));
    }
    let mapped = values("moduleNameMapper").filter_map(|mapper| match mapper {
        Value::Array(paths) => paths.first()?.as_str(),
        path => path.as_str(),
    });
    let has_group = |path: &str| {
        let mut ends = path.split('$').skip(1);
        ends.any(|end| end.starts_with(|char: char| char.is_ascii_digit()))
    };
    inputs.extend(mapped.filter(|path| !has_group(path)).map(module));
    inputs.extend(list("snapshotSerializers").into_iter().map(module));
    inputs.extend(text(&config, "testSequencer").map(|name| prefixed("jest-sequencer-", name)));
    if let Some(path) = text(&config, "prettierPath") {
        inputs.push(module(path).optional(is_in_node_modules(path)));
    }
    let haste = config
        .get("haste")
        .and_then(|haste| haste.get("hasteImplModulePath"));
    inputs.extend(haste.and_then(Value::as_str).map(module));
    let rest = [
        "resolver",
        "testResultsProcessor",
        "snapshotResolver",
        "dependencyExtractor",
        "globalSetup",
        "globalTeardown",
    ];
    inputs.extend(
        rest.into_iter()
            .filter_map(|key| text(&config, key))
            .map(module),
    );
    inputs
}

/// The name with the prefix, if that is installed.
fn with_prefix(prefix: &str, name: &str, dir: &str) -> String {
    let full = format!("{prefix}{name}");
    let mut dirs = Path::new(dir).ancestors();
    let package = package_of(&full).unwrap_or(&full);
    let is_installed = !name.starts_with(['.', '/', '<', '@'])
        && dirs.any(|dir| dir.join("node_modules").join(package).is_dir());
    match is_installed {
        true => full,
        false => name.to_string(),
    }
}

/// A project is a directory or a configuration file, or a pattern for those.
fn find_projects(project: &str, root: &str, file: &ConfigFile) -> Vec<Input> {
    let pattern = in_root(project, root);
    let patterns = [join(&pattern, CONFIG), pattern];
    let files = file.project.glob(file.project.dir, &patterns).into_iter();
    let files = files.filter(|file| {
        let extension = extension(file);
        matches!(
            extension,
            ".js" | ".ts" | ".mjs" | ".mts" | ".cjs" | ".cts" | ".json"
        )
    });
    files.map(|file| Input::config("jest", file)).collect()
}

fn resolve_project(project: &Map<String, Value>, file: &ConfigFile) -> Vec<Input> {
    let dir = match text(project, "rootDir") {
        Some(root) => join(file.project.dir, &in_root(root, file.dir())),
        None => file.dir().to_string(),
    };
    let tests = strings(project.get("testMatch"));
    let is_simple = matches!(text(project, "runner"), None | Some("jest-runner"))
        && !project.contains_key("roots")
        && !project.contains_key("testPathIgnorePatterns")
        && !tests.iter().any(|pattern| pattern.starts_with('!'));
    let tests = tests.into_iter().filter(|_| is_simple);
    let tests = tests.map(|pattern| Input::entry(in_root(pattern, &dir)).within(&dir));
    let found = find_dependencies(project.clone(), &dir, file).into_iter();
    let found = found.map(|input| Input {
        name: in_root(&input.name, &dir),
        ..input
    });
    tests.chain(found).collect()
}

fn find_reporters(config: &Map<String, Value>, root: &str) -> Vec<String> {
    let reporters = names(config.get("reporters")).into_iter();
    let reporters =
        reporters.filter(|name| !matches!(*name, "default" | "github-actions" | "summary"));
    let mut found: Vec<String> = reporters.map(String::from).collect();
    let reporters = config.get("reporters").and_then(Value::as_array);
    for reporter in reporters.into_iter().flatten() {
        let Some(options) = reporter.get(1).filter(|_| reporter[0] == "jest-junit") else {
            continue;
        };
        let defaults = [
            ("testCaseProperties", "junitProperties.js"),
            ("testSuiteProperties", "junitTestCaseProperties.js"),
        ];
        for (key, default) in defaults {
            if let Some(name) = options.get(format!("{key}File")) {
                let dir = options
                    .get(format!("{key}Directory"))
                    .and_then(Value::as_str);
                found.push(join(dir.unwrap_or(root), name.as_str().unwrap_or(default)));
            }
        }
    }
    found
}

fn find_transformer(transformer: &Value, file: &ConfigFile) -> Vec<Input> {
    let Some(items) = transformer.as_array() else {
        return transformer
            .as_str()
            .map(Input::module)
            .into_iter()
            .collect();
    };
    let name = items.first().and_then(Value::as_str);
    let mut inputs: Vec<Input> = name.map(Input::module).into_iter().collect();
    if let Some(options) = items.get(1).filter(|_| name == Some("babel-jest")) {
        inputs.extend(babel::find_dependencies(options, false));
        if let Some(path) = options.get("configFile").and_then(Value::as_str) {
            inputs.push(Input::config(
                "babel",
                match path.contains(ROOT) {
                    true => path.to_string(),
                    false => join(file.project.dir, path),
                },
            ));
        }
    }
    inputs
}
