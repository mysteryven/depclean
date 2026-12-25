//! Finds the code in files that aren't JavaScript, such as Vue components and
//! stylesheets. What a compiler returns is TypeScript with the same imports.

use std::collections::HashMap;

use serde_json::{Map, Value};

use super::{
    config::{Workspace, EXTENSIONS},
    imports::{self, Module},
    path::{extension, relative},
};

mod astro;
mod ember;
mod markup;
mod mdx;
mod prisma;
mod styles;
mod svelte;
mod vue;

#[derive(Clone, Copy)]
enum Compiler {
    Astro,
    AstroMdx,
    Ember,
    Less,
    Mdx,
    /// For files without imports, such as images.
    Nothing,
    Prisma {
        has_client: bool,
    },
    Scss,
    Stylus,
    Svelte,
    Tailwind,
    Tsrx,
    Vue,
}

impl Compiler {
    fn compile(self, text: &str) -> String {
        match self {
            Self::Astro => astro::compile(text),
            Self::AstroMdx => mdx::compile_for_astro(text),
            Self::Ember => ember::compile(text),
            Self::Less => styles::less(text),
            Self::Mdx => mdx::compile(text),
            Self::Nothing => String::new(),
            Self::Prisma { has_client } => prisma::compile(text, has_client),
            Self::Scss => styles::scss(text),
            Self::Stylus => styles::stylus(text),
            Self::Svelte => svelte::compile(text),
            Self::Tailwind => styles::tailwind(text),
            Self::Tsrx => markup::imports(text).join("\n"),
            Self::Vue => vue::compile(text),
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
        &[".mdx"],
        Compiler::Mdx,
        &[
            "@mdx-js/esbuild",
            "@mdx-js/loader",
            "@mdx-js/mdx",
            "@mdx-js/node-loader",
            "@mdx-js/preact",
            "@mdx-js/react",
            "@mdx-js/rollup",
            "@mdx-js/vue",
            "remark-mdx",
        ],
    ),
    rule(
        &[".sass", ".scss"],
        Compiler::Scss,
        &["sass", "sass-embedded", "node-sass"],
    ),
    rule(&[".less"], Compiler::Less, &["less"]),
    rule(&[".styl", ".stylus"], Compiler::Stylus, &["stylus"]),
    rule(
        &[".tsrx"],
        Compiler::Tsrx,
        &[
            "@tsrx/core",
            "@tsrx/react",
            "@tsrx/preact",
            "@tsrx/vue",
            "@tsrx/solid",
            "@tsrx/ripple",
        ],
    ),
];

/// Those that belong to a tool. The configuration can turn them off by its name.
/// The first one for an extension applies.
const FROM_PLUGINS: &[(&str, Rule)] = &[
    ("astro", rule(&[".astro"], Compiler::Astro, &["astro"])),
    (
        "astro",
        rule(
            &[".mdx"],
            Compiler::AstroMdx,
            &["@astrojs/mdx", "@astrojs/starlight"],
        ),
    ),
    (
        "ember",
        rule(
            &[".gjs", ".gts"],
            Compiler::Ember,
            &["ember-cli", "ember-source"],
        ),
    ),
    (
        "fumadocs",
        rule(&[".mdx"], Compiler::Mdx, &["fumadocs-mdx"]),
    ),
    (
        "nuxt",
        rule(&[".vue"], Compiler::Vue, &["nuxt", "nuxt-nightly"]),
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
        "qwik",
        rule(&[".mdx"], Compiler::Mdx, &["@builder.io/qwik-city"]),
    ),
    (
        "rspress",
        rule(&[".mdx"], Compiler::Mdx, &["@rspress/core", "rspress"]),
    ),
    (
        "stencil",
        rule(&[".scss", ".sass"], Compiler::Scss, &["@stencil/sass"]),
    ),
    (
        "storybook",
        rule(
            &[".mdx"],
            Compiler::Mdx,
            &["@storybook/addon-docs", "@storybook/addon-essentials"],
        ),
    ),
    ("svelte", rule(&[".svelte"], Compiler::Svelte, &["svelte"])),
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
    (
        "vue",
        rule(
            &[".vue"],
            Compiler::Vue,
            &["vue", "nuxt", "unplugin-vue", "@vitejs/plugin-vue"],
        ),
    ),
];

/// The compilers of a workspace.
#[derive(Default)]
pub struct Compilers {
    /// By extension.
    found: Vec<(String, Compiler)>,
    /// The packages that turned one on, which is what they are there for.
    pub packages: Vec<&'static str>,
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
            compilers.packages.extend(packages);
        }
        for (plugin, rule) in FROM_PLUGINS {
            let is_used = rule.packages.iter().any(|name| has(name))
                // Addons only have it as a peer dependency.
                || *plugin == "ember" && has_any("ember-source");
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
        let own = self.found.iter().map(|(extension, _)| extension.as_str());
        EXTENSIONS.iter().copied().chain(own)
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
        }
    }

    /// Whether the file can have imports.
    pub fn accepts(&self, file: &str) -> bool {
        let extension = extension(file);
        EXTENSIONS.contains(&extension) || self.first.contains_key(extension)
    }

    /// Returns nothing if the code is invalid.
    pub fn read(&self, file: &str, source: &str) -> Option<Module> {
        let extension = extension(file);
        let Some(first) = self.first.get(extension) else {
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
            "dependencies": { "vue": "*" },
            "devDependencies": { "sass": "*" },
            "peerDependencies": { "svelte": "*", "ember-source": "*" },
        });
        let all = [".sass", ".scss", ".gjs", ".gts", ".vue"];
        assert_eq!(extensions(manifest.clone(), json!({})), all);
        assert_eq!(extensions(manifest, json!({ "vue": false })), all[..4]);
    }

    #[test]
    fn turns_on_by_configuration() {
        let config = json!({ "compilers": { "mdx": true, ".less": true, "vue": true, "jpg": "" } });
        assert_eq!(extensions(json!({}), config), [".mdx", ".less", ".jpg"]);
    }
}
