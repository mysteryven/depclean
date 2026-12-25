//! The tools that are known: where their configuration is, and what that uses.
//!
//! To add a plugin that is only data, add it to `data.rs`. One that reads its
//! configuration gets its own file here, and a line in `RESOLVING`. What the
//! arguments of its program mean is in `commands/tools`.

use std::path::Path;

use oxc_ast::ast::Program;
use oxc_span::SourceType;
use serde_json::Value;

use super::{
    commands::{self, Context},
    config::Workspace,
    glob::{self, is_glob, Globs},
    inputs::Input,
    path::{dirname, extension, join, relative},
    shell::Word,
};
use crate::{package::keys, scan, value};

mod ast;
mod babel;
mod bun;
mod data;
pub mod eslint;
mod jest;
mod lint_staged;
mod node;
mod prettier;
mod run;
mod typescript;

pub use run::{run, Found};

/// The plugins that do more than what `data.rs` has fields for.
const RESOLVING: &[&Plugin] = &[
    &babel::PLUGIN,
    &bun::PLUGIN,
    &eslint::PLUGIN,
    &jest::PLUGIN,
    &lint_staged::PLUGIN,
    &node::PLUGIN,
    &prettier::PLUGIN,
    &typescript::PLUGIN,
];

pub struct Plugin {
    /// Its key in the configuration.
    pub name: &'static str,
    /// Dependencies that enable it. A `*` at the end stands for anything.
    pub enablers: &'static [&'static str],
    /// Another reason to enable it.
    pub is_enabled: Option<fn(&Project) -> bool>,
    pub is_root_only: bool,
    /// Patterns for configuration files, which are entry files too.
    pub config: &'static [&'static str],
    /// Patterns for entry files that are only for development.
    pub entry: &'static [&'static str],
    pub production: &'static [&'static str],
    pub project: &'static [&'static str],
    /// The key of the configuration in `package.json`, unless it's the name.
    pub manifest_key: Option<&'static str>,
    /// Finds what the value of a configuration file uses. A function stands for
    /// what it returns, and what isn't constant is `null` or left out.
    pub resolve_config: Option<fn(&Value, &ConfigFile) -> Vec<Input>>,
    /// Whether to do that for this file.
    pub needs_config: fn(&ConfigFile) -> bool,
    /// Finds what the code of a configuration file uses.
    pub resolve_program: Option<fn(&Program, &ConfigFile) -> FromProgram>,
    /// Finds what is used whatever the configuration is.
    pub resolve: Option<fn(&Project) -> Vec<Input>>,
}

/// Without anything, to fill in the rest of a plugin.
const PLUGIN: Plugin = Plugin {
    name: "",
    enablers: &[],
    is_enabled: None,
    is_root_only: false,
    config: &[],
    entry: &[],
    production: &[],
    project: &[],
    manifest_key: None,
    resolve_config: None,
    needs_config: |_| true,
    resolve_program: None,
    resolve: None,
};

pub struct FromProgram {
    pub inputs: Vec<Input>,
    /// The value of the file isn't needed anymore.
    pub is_complete: bool,
}

pub fn all() -> impl Iterator<Item = &'static Plugin> {
    data::PLUGINS.iter().chain(RESOLVING.iter().copied())
}

/// What the configuration has for a plugin.
#[derive(Default)]
struct Overrides {
    config: Option<Vec<String>>,
    entry: Option<Vec<String>>,
    project: Option<Vec<String>>,
}

impl Overrides {
    fn new(workspace: &Workspace, plugin: &Plugin) -> Self {
        let list = |value: &Value| {
            let items = value::strings(Some(value)).into_iter();
            items.map(String::from).collect::<Vec<_>>()
        };
        match workspace.setting(plugin.name) {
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

/// A workspace, with what plugins can know about it.
pub struct Project<'p> {
    pub root: &'p str,
    pub root_manifest: &'p Value,
    pub dir: &'p str,
    pub manifest: &'p Value,
    pub is_production: bool,
    workspace: &'p Workspace,
    workspaces: &'p [Workspace],
    /// All files that Git doesn't ignore, relative to the root.
    files: &'p [String],
    /// The enabled ones.
    plugins: Vec<&'static Plugin>,
}

/// Finds which plugins each workspace enables.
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
            plugins: Vec::new(),
        };
        let mut dependencies = keys(project.manifest, "dependencies");
        dependencies.extend(keys(project.manifest, "devDependencies"));
        let has = |enabler: &&str| match enabler.strip_suffix('*') {
            Some(start) => dependencies.iter().any(|name| name.starts_with(start)),
            None => dependencies.iter().any(|name| name == enabler),
        };
        let around = |plugin: &Plugin| {
            let around = projects.iter();
            let mut around = around.filter(|other| relative(other.dir, project.dir).is_some());
            around.any(|other| other.has_plugin(plugin.name))
        };
        let plugins = all().filter(|plugin| {
            let is_possible = !plugin.is_root_only || project.dir == root;
            is_possible
                && match workspace.setting(plugin.name) {
                    Some(Value::Bool(is_enabled)) => *is_enabled,
                    Some(value) if !value.is_null() => true,
                    _ => {
                        around(plugin)
                            || plugin.enablers.iter().any(has)
                            || plugin.is_enabled.is_some_and(|check| check(&project))
                    }
                }
        });
        project.plugins = plugins.collect();
        projects.push(project);
    }
    projects
}

impl<'p> Project<'p> {
    pub fn has_plugin(&self, name: &str) -> bool {
        self.plugins.iter().any(|plugin| plugin.name == name)
    }

    /// Whether the configuration has its own entry files for a plugin.
    pub fn has_entry(&self, plugin: &str) -> bool {
        let settings = self.workspace.setting(plugin);
        settings.is_some_and(|settings| settings.get("entry").is_some())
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

    /// What plugins add to the patterns for the files of the project.
    pub fn project_patterns(&self) -> Vec<String> {
        let patterns = self.plugins.iter().flat_map(|plugin| {
            let overrides = Overrides::new(self.workspace, plugin);
            let project = overrides.project;
            project.unwrap_or_else(|| to_owned(plugin.project))
        });
        patterns.collect()
    }

    pub fn config_patterns(&self) -> Vec<String> {
        let patterns = self.plugins.iter().flat_map(|plugin| {
            let overrides = Overrides::new(self.workspace, plugin);
            overrides.config.unwrap_or_else(|| to_owned(plugin.config))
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
        let files = self.files.iter().filter(|file| globs.matches(file));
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
        let manifests = |dir: &str| self.manifest_for(dir);
        let context = Context::new(self.root, self.dir, file, self.manifest, &manifests);
        commands::find(scripts, &context)
    }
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

    fn resolve(&self, plugin: &Plugin) -> Vec<Input> {
        let to_inputs = |value: Option<&Value>| match (plugin.resolve_config, value) {
            (Some(resolve), Some(value)) if !value.is_null() => resolve(value, self),
            _ => Vec::new(),
        };
        if self.name() == "package.json" {
            let key = plugin.manifest_key.unwrap_or(plugin.name);
            let value = key
                .split('.')
                .try_fold(self.project.manifest, |value, key| value.get(key));
            return to_inputs(value);
        }
        if plugin.resolve_config.is_none() && plugin.resolve_program.is_none() {
            return Vec::new();
        }
        let source = std::fs::read(self.path).unwrap_or_default();
        let source = String::from_utf8_lossy(&source);
        let mut inputs = Vec::new();
        if let Some(resolve) = plugin.resolve_program.filter(|_| is_module(self.path)) {
            let types = [SourceType::mjs().with_jsx(true), SourceType::ts()];
            let found = types.into_iter().find_map(|source_type| {
                scan::parse(&source, source_type, |program| resolve(program, self)).ok()
            });
            if let Some(found) = found {
                inputs = found.inputs;
                if found.is_complete {
                    return inputs;
                }
            }
        }
        if plugin.resolve_config.is_some() && (plugin.needs_config)(self) {
            let value = value::parse_config_with_unknown(Path::new(self.path), &source);
            inputs.extend(to_inputs(value.as_ref()));
        }
        inputs
    }
}

fn is_module(path: &str) -> bool {
    super::config::EXTENSIONS.contains(&extension(path))
}

/// Whether a specifier is a path.
fn is_internal(specifier: &str) -> bool {
    (specifier.starts_with(['.', '/'])) && !super::path::is_in_node_modules(specifier)
}

/// The names in a list of names, or of lists that start with one.
fn names(value: Option<&Value>) -> Vec<&str> {
    let items = value.and_then(Value::as_array).into_iter().flatten();
    items
        .filter_map(|item| item.as_str().or_else(|| item.get(0)?.as_str()))
        .collect()
}
