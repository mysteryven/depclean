//! The tools that are known: where their files are, and what those use.
//!
//! To add a tool, add it to the list in `table.rs`. If packages are in its
//! configuration, write a function that finds them, and call it in `read.rs`.
//! What the arguments of its program mean is in `arguments.rs`.

use std::{
    cell::RefCell,
    collections::HashSet,
    path::{Path, PathBuf},
};

use oxc_ast::ast::{Expression, Program};
use oxc_span::SourceType;
use serde_json::Value;

use super::{
    commands::{self, Context},
    config::Workspace,
    glob::{self, is_glob, Globs},
    inputs::{Input, Kind},
    path::{dirname, extension, is_in_node_modules, join, relative},
    resolve::{find_export, first_target, installed_name},
    shell::Word,
};
use crate::{
    package::{keys, package_name, read_json, resolve_module},
    scan,
    value::{self, Place},
};

mod angular;
mod apps;
pub mod arguments;
pub mod ast;
mod babel;
mod bun;
mod bundlers;
mod ci;
mod codegen;
mod commits;
mod css;
mod deploy;
pub mod ember;
pub mod eslint;
mod git_hooks;
mod jest;
mod lint_staged;
mod linters;
pub mod markdown;
mod node;
mod package_managers;
mod prettier;
mod programs;
mod read;
mod run;
mod table;
mod tasks;
pub mod testing;
mod typescript;
mod varlock;
pub mod vite;
pub mod web;

pub use run::{run, Found};

/// Whether there is a tool with this name.
pub fn is_known(name: &str) -> bool {
    table::TOOLS.iter().any(|tool| tool.name == name)
}

/// A tool, and where it has its files.
pub struct Tool {
    /// Its key in the configuration.
    pub name: &'static str,
    /// The packages it comes in. A `*` at the end stands for anything.
    pub packages: &'static [&'static str],
    pub is_root_only: bool,
    /// The key of its configuration in `package.json`, unless it's the name.
    pub key: Option<&'static str>,
    /// Patterns for configuration files, which are entry files too.
    pub config: &'static [&'static str],
    /// Patterns for entry files that are only for development.
    pub entry: &'static [&'static str],
    pub production: &'static [&'static str],
    pub project: &'static [&'static str],
}

/// Without anything, to fill in the rest.
const TOOL: Tool = Tool {
    name: "",
    packages: &[],
    is_root_only: false,
    key: None,
    config: &[],
    entry: &[],
    production: &[],
    project: &[],
};

/// What the code of a file uses.
pub struct FromCode {
    pub inputs: Vec<Input>,
    /// The value of the file isn't needed anymore.
    pub is_complete: bool,
}

impl FromCode {
    /// Everything is found, so the value isn't needed.
    fn complete(inputs: Vec<Input>) -> Self {
        Self {
            inputs,
            is_complete: true,
        }
    }
}

type InValue = fn(&Value, &ConfigFile) -> Vec<Input>;
type InText = fn(&str, &ConfigFile) -> Vec<Input>;

/// What the configuration has for a tool.
#[derive(Default)]
struct Overrides {
    config: Option<Vec<String>>,
    entry: Option<Vec<String>>,
    project: Option<Vec<String>>,
}

impl Overrides {
    fn new(workspace: &Workspace, tool: &Tool) -> Self {
        let list = |value: &Value| {
            let items = value::strings(Some(value)).into_iter();
            items.map(String::from).collect::<Vec<_>>()
        };
        match workspace.setting(tool.name) {
            Some(value @ (Value::String(_) | Value::Array(_))) => Self {
                config: Some(list(value)),
                entry: None,
                project: Some(Vec::new()),
            },
            Some(Value::Object(settings)) => {
                let entry = settings.get("entry").map(list);
                let included = entry.iter().flatten();
                let included = included.filter(|pattern| !pattern.starts_with('!'));
                let project = settings.get("project").map(list);
                Self {
                    config: settings.get("config").map(list),
                    project: Some(project.unwrap_or_else(|| included.cloned().collect())),
                    entry,
                }
            }
            _ => Self::default(),
        }
    }
}

fn to_owned(patterns: &[&str]) -> Vec<String> {
    patterns.iter().map(ToString::to_string).collect()
}

/// A workspace, with what tools can know about it.
pub struct Project<'p> {
    pub root: &'p str,
    pub root_manifest: &'p Value,
    pub dir: &'p str,
    pub manifest: &'p Value,
    pub is_production: bool,
    workspace: &'p Workspace,
    workspaces: &'p [Workspace],
    /// All files that Git doesn't ignore, relative to the root and sorted.
    files: &'p [String],
    /// The enabled ones.
    tools: Vec<&'static Tool>,
}

/// Finds which tools each workspace enables.
pub fn projects<'p>(
    root: &'p str,
    workspaces: &'p [Workspace],
    files: &'p [String],
    is_production: bool,
) -> Vec<Project<'p>> {
    let top = workspaces.iter().find(|workspace| workspace.dir == root);
    let root_manifest = top.map_or(&Value::Null, |workspace| &workspace.manifest);
    let mut projects: Vec<Project> = Vec::new();
    for workspace in workspaces {
        let mut project = Project {
            root,
            root_manifest,
            dir: &workspace.dir,
            manifest: &workspace.manifest,
            is_production,
            workspace,
            workspaces,
            files,
            tools: Vec::new(),
        };
        let mut dependencies = keys(project.manifest, "dependencies");
        dependencies.extend(keys(project.manifest, "devDependencies"));
        let has = |enabler: &&str| match enabler.strip_suffix('*') {
            Some(start) => dependencies.iter().any(|name| name.starts_with(start)),
            None => dependencies.iter().any(|name| name == enabler),
        };
        let around = |tool: &Tool| {
            let around = projects.iter();
            let mut around = around.filter(|other| relative(other.dir, project.dir).is_some());
            around.any(|other| other.uses(tool.name))
        };
        let tools = table::TOOLS.iter().filter(|tool| {
            let is_possible = !tool.is_root_only || project.dir == root;
            is_possible
                && match workspace.setting(tool.name) {
                    Some(Value::Bool(is_enabled)) => *is_enabled,
                    Some(value) if !value.is_null() => true,
                    _ => {
                        around(tool)
                            || tool.packages.iter().any(has)
                            || read::is_used(tool.name, &project)
                    }
                }
        });
        project.tools = tools.collect();
        projects.push(project);
    }
    projects
}

impl<'p> Project<'p> {
    pub fn uses(&self, name: &str) -> bool {
        self.tools.iter().any(|tool| tool.name == name)
    }

    /// Whether the configuration has its own entry files for a tool.
    pub fn has_entry(&self, tool: &str) -> bool {
        let settings = self.workspace.setting(tool);
        settings.is_some_and(|settings| settings.get("entry").is_some())
    }

    /// The names in `dependencies` or the like.
    pub fn listed(&self, kind: &str) -> Vec<String> {
        keys(self.manifest, kind)
    }

    pub fn is_listed(&self, name: &str) -> bool {
        let mut kinds = ["dependencies", "devDependencies"].into_iter();
        kinds.any(|kind| {
            self.manifest
                .get(kind)
                .and_then(|kind| kind.get(name))
                .is_some()
        })
    }

    /// Whether `package.json` starts such a program. Takes its name and arguments.
    pub fn runs(&self, is_wanted: &dyn Fn(&str, &[Word]) -> bool) -> bool {
        runs(self.manifest, is_wanted)
    }

    /// What tools add to the patterns for the files of the project.
    pub fn project_patterns(&self) -> Vec<String> {
        let patterns = self.tools.iter().flat_map(|tool| {
            let overrides = Overrides::new(self.workspace, tool);
            let project = overrides.project;
            project.unwrap_or_else(|| to_owned(tool.project))
        });
        patterns.collect()
    }

    pub fn config_patterns(&self) -> Vec<String> {
        let patterns = self.tools.iter().flat_map(|tool| {
            let overrides = Overrides::new(self.workspace, tool);
            overrides.config.unwrap_or_else(|| to_owned(tool.config))
        });
        patterns.collect()
    }

    /// The files that patterns relative to `dir` match, with their full path.
    pub fn glob(&self, dir: &str, patterns: &[String]) -> Vec<String> {
        let to_relative = |pattern: &String| {
            let (mark, pattern) = match pattern.strip_prefix('!') {
                Some(pattern) => ("!", pattern),
                None => ("", pattern.as_str()),
            };
            Some(format!(
                "{mark}{}",
                relative(self.root, &join(dir, pattern))?
            ))
        };
        let globs = Globs::new(patterns.iter().filter_map(to_relative));
        let files = globs.find(self.files).into_iter();
        files.map(|file| join(self.root, file)).collect()
    }

    /// Like `glob`, but most patterns are just a few names, and Git can ignore
    /// the files.
    fn config_files(&self, patterns: &[String]) -> Vec<String> {
        let (excluded, patterns): (Vec<&String>, Vec<&String>) = patterns
            .iter()
            .partition(|pattern| pattern.starts_with('!'));
        let mut found = Vec::new();
        let mut globs: Vec<String> = Vec::new();
        for pattern in patterns
            .into_iter()
            .flat_map(|pattern| glob::expand(pattern))
        {
            if is_glob(&pattern) || pattern.contains('\\') {
                globs.push(pattern);
                continue;
            }
            let path = join(self.dir, &pattern);
            if Path::new(&path).is_file() && !found.contains(&path) && self.has_exactly(&path) {
                found.push(path);
            }
        }
        if !globs.is_empty() {
            let files = self.glob(self.dir, &globs).into_iter();
            let files: Vec<_> = files.filter(|file| !found.contains(file)).collect();
            found.extend(files);
        }
        if !excluded.is_empty() {
            let is_kept = Globs::new(["**".to_string()].iter().chain(excluded));
            found.retain(|file| is_kept.matches(relative(self.dir, file).unwrap_or(file)));
        }
        found
    }

    /// Some file systems find a file whatever the case of its name is.
    fn has_exactly(&self, path: &str) -> bool {
        let name = path.rsplit('/').next().unwrap_or(path);
        let siblings = std::fs::read_dir(dirname(path)).into_iter().flatten();
        cfg!(target_os = "linux") || siblings.flatten().any(|entry| entry.file_name() == name)
    }

    fn manifest_for(&self, dir: &str) -> Option<&'p Value> {
        let workspaces = self.workspaces.iter();
        let around = workspaces.filter(|other| relative(&other.dir, dir).is_some());
        let closest = around.max_by_key(|other| other.dir.len())?;
        Some(&closest.manifest)
    }

    /// What commands in `file` use.
    fn commands<S: AsRef<str>>(
        &self,
        scripts: impl IntoIterator<Item = S>,
        file: &str,
    ) -> Vec<Input> {
        self.commands_in(self.dir, scripts, file)
    }

    /// Like `commands`, for ones that run in another directory.
    fn commands_in<S: AsRef<str>>(
        &self,
        dir: &str,
        scripts: impl IntoIterator<Item = S>,
        file: &str,
    ) -> Vec<Input> {
        let manifests = |dir: &str| self.manifest_for(dir);
        let manifest = self.manifest_for(dir).unwrap_or(self.manifest);
        let context = Context::new(self.root, dir, file, manifest, &manifests);
        commands::find(scripts, &context)
    }

    /// Where a package is installed, and its manifest.
    fn installed(&self, name: &str) -> Option<(PathBuf, Value)> {
        find_installed(Path::new(self.dir), name)
    }

    /// The dependencies that a tool finds by what their `package.json` has. Those
    /// that aren't installed only have their name to tell.
    fn installed_for(&self, tool: &str, is_wanted: impl Fn(&Value) -> bool) -> Vec<String> {
        let mut names = keys(self.manifest, "dependencies");
        names.extend(keys(self.manifest, "devDependencies"));
        names.retain(|name| {
            let installed = self.installed(name);
            installed.map_or(name.contains(tool), |(_, manifest)| is_wanted(&manifest))
        });
        names
    }

    /// The values that a configuration file can have, for a tool in `dir`.
    fn values_in(&self, path: &str, source: &str, dir: &str) -> Vec<Value> {
        let find_module = |specifier: &str| self.find_module(specifier);
        let place = Place {
            cwd: dir,
            find_module: &find_module,
            argument: None,
        };
        value::parse_variants(Path::new(path), source, place)
    }

    /// The file that an import of another workspace leads to.
    fn find_module(&self, specifier: &str) -> Option<PathBuf> {
        let name = package_name(specifier)?;
        let mut workspaces = self.workspaces.iter();
        let workspace = workspaces.find(|workspace| workspace.package_name() == name)?;
        let rest = &specifier[name.len()..];
        find_in_package(Path::new(&workspace.dir), &workspace.manifest, rest)
    }

    /// The same for an installed package with a shared configuration, and the
    /// packages that it brings itself. Those of tools have their whole program.
    fn find_shared(&self, specifier: &str) -> Option<(PathBuf, Vec<String>)> {
        let name = package_name(specifier)?;
        if !name.contains("config") && !name.contains("preset") {
            return None;
        }
        let (dir, manifest) = find_installed(Path::new(self.dir), &name)?;
        let file = find_in_package(&dir, &manifest, &specifier[name.len()..])?;
        Some((file, keys(&manifest, "dependencies")))
    }

    /// Whether a file or directory is there.
    pub fn has(&self, path: &str) -> bool {
        Path::new(&join(self.dir, path)).exists()
    }
}

/// The file for a subpath of a package, such as `/a` or nothing.
fn find_in_package(dir: &Path, manifest: &Value, subpath: &str) -> Option<PathBuf> {
    let Some(exports) = manifest.get("exports") else {
        return resolve_module(&dir.join(subpath.trim_start_matches('/')));
    };
    let found = find_export(exports, format!(".{subpath}").into())?;
    let target = first_target(found.target)?;
    let target = target.replace('*', found.rest.as_deref().unwrap_or_default());
    resolve_module(&dir.join(target))
}

/// Finds what code in `dir` gets when it imports a package.
fn find_installed(dir: &Path, name: &str) -> Option<(PathBuf, Value)> {
    dir.ancestors().find_map(|dir| {
        let path = dir.join("node_modules").join(name);
        let manifest = read_json(&path.join("package.json")).ok()?;
        // pnpm has the dependencies of a package next to where its link leads.
        Some((path.canonicalize().unwrap_or(path), manifest))
    })
}

/// Whether the manifest has a dependency, of whatever kind.
pub fn lists(manifest: &Value, name: &str) -> bool {
    let kinds = [
        "dependencies",
        "devDependencies",
        "peerDependencies",
        "optionalDependencies",
    ];
    let mut kinds = kinds.iter().filter_map(|kind| manifest.get(kind));
    kinds.any(|packages| packages.get(name).is_some())
}

/// The major version of a dependency.
fn major(manifest: &Value, name: &str) -> Option<u32> {
    let mut kinds = ["dependencies", "devDependencies"].into_iter();
    let range = kinds.find_map(|kind| manifest.get(kind)?.get(name)?.as_str())?;
    let digits = range.trim_start_matches(|char: char| !char.is_ascii_digit());
    let end = digits.find(|char: char| !char.is_ascii_digit());
    digits[..end.unwrap_or(digits.len())].parse().ok()
}

fn runs(manifest: &Value, is_wanted: &dyn Fn(&str, &[Word]) -> bool) -> bool {
    let scripts = manifest.get("scripts").and_then(Value::as_object);
    let mut scripts = scripts.into_iter().flatten();
    scripts.any(|(_, script)| {
        let script = script.as_str().unwrap_or_default();
        commands::runs(script, is_wanted)
    })
}

/// A configuration file, or the part for it in `package.json`.
pub struct ConfigFile<'c> {
    pub project: &'c Project<'c>,
    pub path: &'c str,
    /// The key of its part of `package.json`.
    pub key: &'static str,
    /// Another configuration file names it.
    pub is_nested: bool,
}

impl ConfigFile<'_> {
    pub fn dir(&self) -> &str {
        dirname(self.path)
    }

    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(self.path)
    }

    /// What commands in this file use.
    pub fn commands<S: AsRef<str>>(&self, scripts: impl IntoIterator<Item = S>) -> Vec<Input> {
        self.project.commands(scripts, self.path)
    }

    /// The same, for commands that run in `dir`.
    pub fn commands_in<S: AsRef<str>>(
        &self,
        dir: &str,
        scripts: impl IntoIterator<Item = S>,
    ) -> Vec<Input> {
        self.find_commands(dir, scripts, false)
    }

    /// The same, but programs may come from elsewhere.
    pub fn optional_commands_in<S: AsRef<str>>(
        &self,
        dir: &str,
        scripts: impl IntoIterator<Item = S>,
    ) -> Vec<Input> {
        self.find_commands(dir, scripts, true)
    }

    fn find_commands<S: AsRef<str>>(
        &self,
        dir: &str,
        scripts: impl IntoIterator<Item = S>,
        is_optional: bool,
    ) -> Vec<Input> {
        let project = self.project;
        let manifests = |dir: &str| project.manifest_for(dir);
        let manifest = project.manifest_for(dir).unwrap_or(project.manifest);
        let mut context = Context::new(project.root, dir, self.path, manifest, &manifests);
        context.is_optional = is_optional;
        let mut inputs = commands::find(scripts, &context);
        for input in &mut inputs {
            input.dir.get_or_insert_with(|| dir.to_string());
        }
        inputs
    }

    /// The value of another file that this one names.
    fn read(&self, path: &str) -> Option<Value> {
        let source = std::fs::read_to_string(path).ok()?;
        let values = self.project.values_in(path, &source, self.project.dir);
        values.into_iter().next()
    }

    /// The value of an expression in this file, if it's constant.
    fn evaluate(&self, program: &Program, expression: &Expression) -> Option<Value> {
        let find_module = |specifier: &str| self.project.find_module(specifier);
        let place = Place {
            cwd: self.project.dir,
            find_module: &find_module,
            argument: None,
        };
        value::evaluate(program, Path::new(self.path), place, expression)
    }

    fn is_manifest(&self) -> bool {
        self.name() == "package.json"
    }

    fn source(&self) -> String {
        let source = std::fs::read(self.path).unwrap_or_default();
        String::from_utf8_lossy(&source).into_owned()
    }

    /// Finds what the value of this file uses. A function stands for what it
    /// returns, and what isn't constant is `null` or left out.
    fn read_value(&self, find: InValue) -> Vec<Input> {
        if self.is_manifest() {
            let mut keys = self.key.split('.');
            let value = keys.try_fold(self.project.manifest, |value, key| value.get(key));
            let value = value.filter(|value| !value.is_null());
            return value.map_or(Vec::new(), |value| find(value, self));
        }
        self.read_value_of(&self.source(), find)
    }

    fn read_value_of(&self, source: &str, find: InValue) -> Vec<Input> {
        // The name of the configuration to use.
        let argument = (self.key == "mikro-orm").then_some("default");
        let project = self.project;
        let brought = RefCell::new(HashSet::new());
        let find_module = |specifier: &str| {
            project.find_module(specifier).or_else(|| {
                let (file, packages) = project.find_shared(specifier)?;
                brought.borrow_mut().extend(packages);
                Some(file)
            })
        };
        let place = Place {
            cwd: project.dir,
            find_module: &find_module,
            argument,
        };
        let mut values = value::parse_variants(Path::new(self.path), source, place);
        if values.is_empty() {
            // The files that a tool finds by itself don't depend on its value.
            values.push(Value::Null);
        }
        let mut inputs = Vec::new();
        for mut input in values.iter().flat_map(|value| find(value, self)) {
            // Those only count if the project has them as well.
            let name = match is_in_node_modules(&input.name) {
                true => Some(installed_name(&input.name)),
                false => package_name(&input.name),
            };
            input.is_optional |= name.is_some_and(|name| brought.borrow().contains(&name));
            if !inputs.contains(&input) {
                inputs.push(input);
            }
        }
        inputs
    }

    /// Finds what the code of this file uses.
    fn read_code(&self, find: fn(&Program, &ConfigFile) -> Vec<Input>) -> Vec<Input> {
        self.parse(&self.source(), find).unwrap_or_default()
    }

    /// The same, but the value of the file can have more.
    fn read_code_or_value(
        &self,
        find: fn(&Program, &ConfigFile) -> FromCode,
        find_in_value: InValue,
    ) -> Vec<Input> {
        if self.is_manifest() {
            return self.read_value(find_in_value);
        }
        let source = self.source();
        let mut inputs = Vec::new();
        if let Some(found) = self.parse(&source, find) {
            inputs = found.inputs;
            if found.is_complete {
                return inputs;
            }
        }
        for input in self.read_value_of(&source, find_in_value) {
            if !inputs.contains(&input) {
                inputs.push(input);
            }
        }
        inputs
    }

    fn parse<T>(&self, source: &str, find: fn(&Program, &ConfigFile) -> T) -> Option<T> {
        if !super::config::EXTENSIONS.contains(&extension(self.path)) {
            return None;
        }
        let types = [SourceType::mjs().with_jsx(true), SourceType::ts()];
        types.into_iter().find_map(|source_type| {
            scan::parse(source, source_type, |program| find(program, self)).ok()
        })
    }

    /// Finds what a script for a shell uses.
    fn read_text(&self, find: InText) -> Vec<Input> {
        match extension(self.path) {
            "" | ".sh" => find(&self.source(), self),
            _ => Vec::new(),
        }
    }

    fn read_text_or_value(&self, find: InText, find_in_value: InValue) -> Vec<Input> {
        match extension(self.path) {
            "" | ".sh" => self.read_text(find),
            _ => self.read_value(find_in_value),
        }
    }
}

/// Whether a specifier is a path.
fn is_internal(specifier: &str) -> bool {
    (specifier.starts_with(['.', '/'])) && !super::path::is_in_node_modules(specifier)
}

/// A path leads to a file, and a name to a package.
fn module_or_package(name: &str) -> Input {
    match is_internal(name) {
        true => Input::module(name),
        false => Input::package(name),
    }
}

/// An entry file, with or without its extension.
fn file(path: impl Into<String>) -> Input {
    Input::new(Kind::File, path)
}

/// The text of a property, if there is any.
fn text<'v>(value: &'v Value, key: &str) -> Option<&'v str> {
    let text = value.get(key)?.as_str()?;
    (!text.is_empty()).then_some(text)
}

/// A command with these words.
fn quote(words: &[&str]) -> String {
    let words = words.iter().map(|word| word.replace('\'', r"'\''"));
    let words: Vec<String> = words.map(|word| format!("'{word}'")).collect();
    words.join(" ")
}

/// The values of an object.
fn values(value: Option<&Value>) -> impl Iterator<Item = &Value> {
    let map = value.and_then(Value::as_object);
    map.into_iter().flat_map(|map| map.values())
}

/// The items of a list.
fn items(value: Option<&Value>) -> &[Value] {
    let items = value.and_then(Value::as_array);
    items.map_or(&[], Vec::as_slice)
}

/// The names in a list of names, or of lists that start with one.
fn names(value: Option<&Value>) -> Vec<&str> {
    let items = value.and_then(Value::as_array).into_iter().flatten();
    items
        .filter_map(|item| item.as_str().or_else(|| item.get(0)?.as_str()))
        .collect()
}

/// The items of a list, or the only one, which doesn't have to be in a list.
fn one_or_more(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        value => std::slice::from_ref(value),
    }
}

/// The strings in a value, such as `a` or `{ b: [a] }`.
fn texts(value: Option<&Value>) -> Vec<&str> {
    match value {
        Some(Value::String(text)) => vec![text],
        Some(Value::Array(items)) => items.iter().flat_map(|item| texts(Some(item))).collect(),
        Some(Value::Object(map)) => map.values().flat_map(|item| texts(Some(item))).collect(),
        _ => Vec::new(),
    }
}
