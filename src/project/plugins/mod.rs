//! The tools that are known: where their configuration is, and what that uses.
//!
//! To add a plugin that is only data, add it to `data.rs`. One that reads its
//! configuration gets its own file here, and a line in `RESOLVING`. What the
//! arguments of its program mean is in `commands/tools`.

use std::path::Path;

use oxc_ast::ast::{Expression, Program};
use oxc_span::SourceType;
use serde_json::Value;

use super::{
    commands::{self, Context},
    config::Workspace,
    glob::{self, is_glob, Globs},
    inputs::{Input, Kind},
    path::{dirname, extension, join, relative},
    shell::Word,
};
use crate::{
    package::{keys, read_json},
    scan, value,
};

mod angular;
mod apps;
mod ast;
mod babel;
mod bun;
mod bundlers;
mod ci;
mod codegen;
mod commits;
mod css;
mod data;
mod deploy;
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
mod run;
mod tasks;
pub mod testing;
mod typescript;
pub mod vite;
mod web;

pub use run::{run, Found};

/// The plugins that do more than what `data.rs` has fields for.
const RESOLVING: &[&Plugin] = &[
    &angular::PLUGIN,
    &apps::CAPACITOR,
    &apps::ELECTRON_BUILDER,
    &apps::ELECTRON_FORGE,
    &apps::EXPO,
    &apps::EXPO_ROUTER,
    &apps::METRO,
    &apps::REACT_NATIVE,
    &apps::TAURI,
    &babel::PLUGIN,
    &bun::PLUGIN,
    &bundlers::ESBUILD,
    &bundlers::NITRO,
    &bundlers::PARCEL,
    &bundlers::PRECONSTRUCT,
    &bundlers::ROLLDOWN,
    &bundlers::ROLLUP,
    &bundlers::RSBUILD,
    &bundlers::RSLIB,
    &bundlers::RSPACK,
    &bundlers::RSPRESS,
    &bundlers::SWC,
    &bundlers::TSDOWN,
    &bundlers::TSUP,
    &bundlers::UNBUILD,
    &bundlers::WEBPACK,
    &ci::GITHUB_ACTION,
    &ci::GITHUB_ACTIONS,
    &ci::TRAVIS,
    &codegen::CONVEX,
    &codegen::DRIZZLE,
    &codegen::GRAPHQL_CODEGEN,
    &codegen::GRAPHQL_CONFIG,
    &codegen::KNEX,
    &codegen::MIKRO_ORM,
    &codegen::ORVAL,
    &codegen::PAYLOAD,
    &codegen::PRISMA,
    &codegen::RELAY,
    &codegen::SANITY,
    &commits::CHANGESETS,
    &commits::COMMITIZEN,
    &commits::COMMITLINT,
    &commits::RELEASE_IT,
    &commits::SEMANTIC_RELEASE,
    &css::ICONS,
    &css::PANDA_CSS,
    &css::POSTCSS,
    &css::SVGR,
    &css::UNOCSS,
    &deploy::AWS_CDK,
    &deploy::CLOUDFLARE,
    &deploy::NETLIFY,
    &deploy::OSLS,
    &deploy::PM2,
    &deploy::SERVERLESS,
    &deploy::SST,
    &deploy::SUPABASE,
    &deploy::TRIGGER_DEV,
    &deploy::VERCEL,
    &deploy::WRANGLER,
    &eslint::PLUGIN,
    &git_hooks::GIT_HOOKS,
    &git_hooks::HUSKY,
    &git_hooks::LEFTHOOK,
    &git_hooks::NANO_STAGED,
    &git_hooks::PRE_COMMIT,
    &git_hooks::SIMPLE_GIT_HOOKS,
    &git_hooks::YORKIE,
    &jest::PLUGIN,
    &lint_staged::PLUGIN,
    &linters::BIOME,
    &linters::CSPELL,
    &linters::EMBER_TEMPLATE_LINT,
    &linters::LINTHTML,
    &linters::NPM_PACKAGE_JSON_LINT,
    &linters::OXLINT,
    &linters::SIZE_LIMIT,
    &linters::STYLELINT,
    &linters::XO,
    &markdown::MARKDOWNLINT,
    &markdown::MDXLINT,
    &markdown::REMARK,
    &markdown::TEXTLINT,
    &node::PLUGIN,
    &package_managers::PNPM,
    &package_managers::YARN,
    &prettier::PLUGIN,
    &programs::BUF,
    &programs::HARDHAT,
    &programs::MCP,
    &programs::NEST,
    &programs::OCLIF,
    &programs::PINO,
    &programs::RAYCAST,
    &programs::REMOTION,
    &programs::STENCIL,
    &programs::TYPEDOC,
    &programs::WXT,
    &tasks::MISE,
    &tasks::MOONREPO,
    &tasks::NX,
    &tasks::TASKFILE,
    &tasks::TURBO,
    &tasks::WIREIT,
    &testing::AVA,
    &testing::BORP,
    &testing::CUCUMBER,
    &testing::CYPRESS,
    &testing::EVALITE,
    &testing::JASMINE,
    &testing::KARMA,
    &testing::LADLE,
    &testing::MOCHA,
    &testing::MSW,
    &testing::NODEMON,
    &testing::NYC,
    &testing::PLAYWRIGHT,
    &testing::PLAYWRIGHT_CT,
    &testing::REACT_COSMOS,
    &testing::RSTEST,
    &testing::STORYBOOK,
    &testing::STRYKER,
    &testing::TSD,
    &testing::TSX,
    &testing::WEBDRIVER_IO,
    &testing::WEB_TEST_RUNNER,
    &typescript::PLUGIN,
    &vite::ELECTRON,
    &vite::PWA_IN_NUXT,
    &vite::VITE,
    &vite::VITEST,
    &web::ASTRO,
    &web::ASTRO_OG_CANVAS,
    &web::DOCUSAURUS,
    &web::ELEVENTY,
    &web::EMBER,
    &web::GATSBY,
    &web::LUNARIA,
    &web::NEXT,
    &web::NEXT_MDX,
    &web::NUXT,
    &web::QUASAR,
    &web::QWIK,
    &web::REACT_ROUTER,
    &web::STARLIGHT,
    &web::SVELTEKIT,
    &web::TANSTACK_ROUTER,
    &web::VUE,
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
    /// Finds what files without an extension or with `.sh` use, instead of
    /// reading a value.
    pub resolve_text: Option<fn(&str, &ConfigFile) -> Vec<Input>>,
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
    resolve_text: None,
    resolve: None,
};

pub struct FromProgram {
    pub inputs: Vec<Input>,
    /// The value of the file isn't needed anymore.
    pub is_complete: bool,
}

impl FromProgram {
    /// Everything is found, so the value isn't needed.
    fn complete(inputs: Vec<Input>) -> Self {
        Self {
            inputs,
            is_complete: true,
        }
    }
}

pub fn all() -> impl Iterator<Item = &'static Plugin> {
    data::PLUGINS.iter().chain(RESOLVING.iter().copied())
}

/// Where tools with https://github.com/cosmiconfig/cosmiconfig look for their
/// configuration, besides `package.json`.
macro_rules! cosmiconfig {
    ($name:literal) => {
        concat!(
            "{{.,.config/}",
            $name,
            "rc{,.{json,yaml,yml,js,ts,cjs,mjs}},",
            $name,
            ".config.{js,ts,cjs,mjs}}"
        )
    };
}
use cosmiconfig;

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
    /// All files that Git doesn't ignore, relative to the root and sorted.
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

    /// The dependencies that a tool finds by what their `package.json` has. Those
    /// that aren't installed only have their name to tell.
    fn installed_for(&self, tool: &str, is_wanted: impl Fn(&Value) -> bool) -> Vec<String> {
        let mut names = keys(self.manifest, "dependencies");
        names.extend(keys(self.manifest, "devDependencies"));
        names.retain(|name| {
            let mut dirs = Path::new(self.dir).ancestors();
            let manifest = dirs.find_map(|dir| {
                let path = dir.join("node_modules").join(name).join("package.json");
                read_json(&path).ok()
            });
            manifest.map_or(name.contains(tool), |manifest| is_wanted(&manifest))
        });
        names
    }

    /// Whether a file or directory is there.
    pub fn has(&self, path: &str) -> bool {
        Path::new(&join(self.dir, path)).exists()
    }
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
        let values = value::parse_variants(Path::new(path), &source, self.project.dir);
        values.into_iter().next()
    }

    /// The value of an expression in this file, if it's constant.
    fn evaluate(&self, program: &Program, expression: &Expression) -> Option<Value> {
        value::evaluate(program, Path::new(self.path), self.project.dir, expression)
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
        let resolve_text = plugin.resolve_text;
        let resolve_text = resolve_text.filter(|_| matches!(extension(self.path), "" | ".sh"));
        let is_resolving = plugin.resolve_config.is_some() || plugin.resolve_program.is_some();
        if !is_resolving && resolve_text.is_none() {
            return Vec::new();
        }
        let source = std::fs::read(self.path).unwrap_or_default();
        let source = String::from_utf8_lossy(&source);
        if let Some(resolve) = resolve_text {
            return resolve(&source, self);
        }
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
        let resolve_config = plugin.resolve_config;
        if let Some(resolve) = resolve_config.filter(|_| (plugin.needs_config)(self)) {
            let path = Path::new(self.path);
            let mut values = value::parse_variants(path, &source, self.project.dir);
            if values.is_empty() {
                // The files that a tool finds by itself don't depend on its value.
                values.push(Value::Null);
            }
            for input in values.iter().flat_map(|value| resolve(value, self)) {
                if !inputs.contains(&input) {
                    inputs.push(input);
                }
            }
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
