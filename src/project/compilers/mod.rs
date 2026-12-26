//! Finds the imports of files that aren't JavaScript, such as stylesheets. What a
//! compiler returns is TypeScript with the same imports.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value};

use super::{
    config::{Workspace, EXTENSIONS},
    imports::{self, Module},
    path::{extension, relative},
};

mod ember;
mod html;
mod prisma;
mod styles;

#[derive(Clone, Copy)]
enum Compiler {
    Ember,
    Less,
    /// For files without imports, such as images.
    Nothing,
    Prisma {
        has_client: bool,
    },
    Scss,
    Stylus,
    Tailwind,
}

impl Compiler {
    fn compile(self, text: &str) -> String {
        match self {
            Self::Ember => ember::compile(text),
            Self::Less => styles::less(text),
            Self::Nothing => String::new(),
            Self::Prisma { has_client } => prisma::compile(text, has_client),
            Self::Scss => styles::scss(text),
            Self::Stylus => styles::stylus(text),
            Self::Tailwind => styles::tailwind(text),
        }
    }
}

struct Rule {
    extensions: &'static [&'static str],
    compiler: Compiler,
    /// Any of these turns it on.
    packages: &'static [&'static str],
}

const fn rule(
    extensions: &'static [&'static str],
    compiler: Compiler,
    packages: &'static [&'static str],
) -> Rule {
    Rule {
        extensions,
        compiler,
        packages,
    }
}

/// These can also be turned on in the configuration.
const BUILT_IN: &[Rule] = &[
    rule(
        &[".sass", ".scss"],
        Compiler::Scss,
        &["sass", "sass-embedded", "node-sass"],
    ),
    rule(&[".less"], Compiler::Less, &["less"]),
    rule(&[".styl", ".stylus"], Compiler::Stylus, &["stylus"]),
];

/// Those that belong to a tool. The configuration can turn them off by its name.
/// The first one for an extension applies.
const FROM_PLUGINS: &[(&str, Rule)] = &[
    (
        "ember",
        rule(
            &[".gjs", ".gts"],
            Compiler::Ember,
            &["ember-cli", "ember-source"],
        ),
    ),
    (
        "prisma",
        rule(
            &[".prisma"],
            Compiler::Prisma { has_client: false },
            &["prisma"],
        ),
    ),
    (
        "stencil",
        rule(&[".scss", ".sass"], Compiler::Scss, &["@stencil/sass"]),
    ),
    (
        "tailwind",
        rule(
            &[".css"],
            Compiler::Tailwind,
            &[
                "tailwindcss",
                "@tailwindcss/vite",
                "@tailwindcss/webpack",
                "@tailwindcss/postcss",
                "@tailwindcss/cli",
            ],
        ),
    ),
];

/// The compilers of a workspace.
#[derive(Default)]
pub struct Compilers {
    /// By extension.
    found: Vec<(String, Compiler)>,
    /// The packages that turned one on, with the extensions they are there for.
    pub packages: Vec<(&'static str, &'static [&'static str])>,
}

impl Compilers {
    /// `enabled` is what the configuration has for `compilers`, and `settings`
    /// can turn plugins off.
    pub fn new(manifest: &Value, enabled: Option<&Value>, settings: &Map<String, Value>) -> Self {
        let has_in = |kinds: &[&str], name: &str| {
            let mut kinds = kinds.iter();
            kinds.any(|kind| {
                manifest
                    .get(*kind)
                    .is_some_and(|kind| kind.get(name).is_some())
            })
        };
        let has = |name: &str| has_in(&["dependencies", "devDependencies"], name);
        let has_any =
            |name: &str| has(name) || has_in(&["peerDependencies", "optionalDependencies"], name);
        let enabled = enabled.and_then(Value::as_object).into_iter().flatten();
        let enabled =
            enabled.map(|(name, value)| (format!(".{}", name.trim_start_matches('.')), value));
        let enabled: Vec<(String, &Value)> = enabled.collect();
        let is_enabled = |extension: &str| {
            let mut enabled = enabled.iter();
            enabled.any(|(name, value)| name == extension && **value == Value::Bool(true))
        };

        let mut compilers = Self::default();
        for rule in BUILT_IN {
            let packages = rule.packages.iter().copied();
            let packages: Vec<&str> = packages.filter(|name| has(name)).collect();
            for extension in rule.extensions {
                if !packages.is_empty() || is_enabled(extension) {
                    compilers.add(extension, rule.compiler);
                }
            }
            let packages = packages.into_iter();
            let packages = packages.map(|name| (name, rule.extensions));
            compilers.packages.extend(packages);
        }
        for (plugin, rule) in FROM_PLUGINS {
            // An addon can leave the framework to the app.
            let is_used = rule
                .packages
                .iter()
                .any(|name| has(name) || *plugin == "ember" && has_in(&["peerDependencies"], name));
            if !is_used || settings.get(*plugin) == Some(&Value::Bool(false)) {
                continue;
            }
            let compiler = match rule.compiler {
                Compiler::Prisma { .. } => Compiler::Prisma {
                    has_client: has_any("@prisma/client"),
                },
                compiler => compiler,
            };
            for extension in rule.extensions {
                compilers.add(extension, compiler);
            }
        }
        // Nothing here can run a function, but `() => ""` isn't hard to guess.
        for (extension, value) in &enabled {
            if value.as_str() == Some("") {
                compilers.add(extension, Compiler::Nothing);
            }
        }
        compilers
    }

    fn add(&mut self, extension: &str, compiler: Compiler) {
        if self.get(extension).is_none() {
            self.found.push((extension.to_string(), compiler));
        }
    }

    fn get(&self, extension: &str) -> Option<Compiler> {
        let mut found = self.found.iter();
        let found = found.find(|(name, _)| *name == extension);
        found.map(|(_, compiler)| *compiler)
    }

    /// Those of JavaScript, and those of the compilers.
    pub fn extensions(&self) -> impl Iterator<Item = &str> {
        EXTENSIONS.iter().copied().chain(self.own_extensions())
    }

    pub fn own_extensions(&self) -> impl Iterator<Item = &str> {
        self.found.iter().map(|(extension, _)| extension.as_str())
    }
}

/// Reads the files of all workspaces.
pub struct Reader<'w> {
    /// The deepest one comes first.
    workspaces: Vec<&'w Workspace>,
    /// The first compiler for each extension, for workspaces without one.
    first: HashMap<&'w str, Compiler>,
    /// Those that have a compiler.
    pub extensions: Vec<&'w str>,
    /// Pages that a tool starts with. Others aren't read.
    pages: HashSet<String>,
}

impl<'w> Reader<'w> {
    pub fn new(workspaces: &'w [Workspace]) -> Self {
        let mut first = HashMap::new();
        let mut extensions = Vec::new();
        for workspace in workspaces {
            for (extension, compiler) in &workspace.compilers.found {
                first.entry(extension.as_str()).or_insert_with(|| {
                    extensions.push(extension.as_str());
                    *compiler
                });
            }
        }
        let mut workspaces: Vec<&Workspace> = workspaces.iter().collect();
        workspaces.sort_by_key(|workspace| std::cmp::Reverse(workspace.dir.len()));
        Self {
            workspaces,
            first,
            extensions,
            pages: HashSet::new(),
        }
    }

    pub fn add_pages<'f>(&mut self, files: impl Iterator<Item = &'f String>) {
        let pages = files.filter(|file| extension(file) == ".html");
        self.pages.extend(pages.cloned());
    }

    /// Whether the file can have imports.
    pub fn accepts(&self, file: &str) -> bool {
        let extension = extension(file);
        EXTENSIONS.contains(&extension)
            || self.first.contains_key(extension)
            || self.pages.contains(file)
    }

    /// Returns nothing if the code is invalid.
    pub fn read(&self, file: &str, source: &str) -> Option<Module> {
        let extension = extension(file);
        let Some(first) = self.first.get(extension) else {
            if self.pages.contains(file) {
                return imports::find(&format!("{file}.ts"), &html::compile(source));
            }
            return imports::find(file, source);
        };
        let mut workspaces = self.workspaces.iter();
        let owner = workspaces.find(|workspace| relative(&workspace.dir, file).is_some());
        let own = owner.and_then(|workspace| workspace.compilers.get(extension));
        let code = own.unwrap_or(*first).compile(source);
        imports::find(&format!("{file}.ts"), &code)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn extensions(manifest: Value, config: Value) -> Vec<String> {
        let settings = config.as_object().unwrap();
        let compilers = Compilers::new(&manifest, config.get("compilers"), settings);
        let found = compilers.found.into_iter();
        found.map(|(extension, _)| extension).collect()
    }

    #[test]
    fn turns_on_by_dependency() {
        let manifest = json!({
            "dependencies": { "tailwindcss": "*" },
            "devDependencies": { "sass": "*" },
            "peerDependencies": { "less": "*" },
        });
        let all = [".sass", ".scss", ".css"];
        assert_eq!(extensions(manifest.clone(), json!({})), all);
        assert_eq!(extensions(manifest, json!({ "tailwind": false })), all[..2]);
    }

    #[test]
    fn turns_on_by_configuration() {
        let config =
            json!({ "compilers": { "scss": true, ".less": true, "vue": true, "jpg": "" } });
        assert_eq!(extensions(json!({}), config), [".scss", ".less", ".jpg"]);
    }
}
