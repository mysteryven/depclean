//! Matches text with the declared packages.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use crate::package::{keys, package_name, Packages};

/// Commands of packages that have another name. This is for projects that aren't
/// installed. Otherwise the packages say which commands they have.
const COMMANDS: &[(&str, &[&str])] = &[
    ("all-contributors", &["all-contributors-cli"]),
    ("api-extractor", &["@microsoft/api-extractor"]),
    ("attw", &["@arethetypeswrong/cli"]),
    ("babel", &["@babel/cli"]),
    ("babel-node", &["@babel/node"]),
    ("biome", &["@biomejs/biome"]),
    ("buf", &["@bufbuild/buf"]),
    ("cap", &["@capacitor/cli"]),
    ("cdk", &["aws-cdk"]),
    ("changeset", &["@changesets/cli"]),
    ("commitlint", &["@commitlint/cli"]),
    ("conventional-changelog", &["conventional-changelog-cli"]),
    ("cross-env-shell", &["cross-env"]),
    ("docusaurus", &["@docusaurus/core"]),
    ("dotenv", &["dotenv-cli"]),
    ("electron-forge", &["@electron-forge/cli"]),
    ("electron-rebuild", &["@electron/rebuild"]),
    ("eleventy", &["@11ty/eleventy"]),
    ("ember", &["ember-cli"]),
    ("flow", &["flow-bin"]),
    ("formatjs", &["@formatjs/cli"]),
    ("fusv", &["find-unused-sass-variables"]),
    ("glint", &["@glint/core"]),
    ("graphql-codegen", &["@graphql-codegen/cli"]),
    ("grunt", &["grunt-cli"]),
    ("gulp", &["gulp-cli"]),
    ("jest", &["jest-cli"]),
    ("jsonlint", &["@prantlf/jsonlint"]),
    ("karma", &["karma-cli"]),
    ("ladle", &["@ladle/react"]),
    ("lhci", &["@lhci/cli"]),
    ("lingui", &["@lingui/cli"]),
    ("manypkg", &["@manypkg/cli"]),
    ("markdownlint", &["markdownlint-cli"]),
    ("mikro-orm", &["@mikro-orm/cli"]),
    ("mmdc", &["@mermaid-js/mermaid-cli"]),
    ("nest", &["@nestjs/cli"]),
    ("ng", &["@angular/cli"]),
    ("ngc", &["@angular/compiler-cli"]),
    ("npm-run-all", &["npm-run-all2"]),
    ("nuxi", &["nuxt"]),
    (
        "openapi-generator-cli",
        &["@openapitools/openapi-generator-cli"],
    ),
    ("openapi-ts", &["@hey-api/openapi-ts"]),
    ("panda", &["@pandacss/dev"]),
    ("percy", &["@percy/cli"]),
    ("playwright", &["@playwright/test"]),
    ("postcss", &["postcss-cli"]),
    ("prettier-eslint", &["prettier-eslint-cli"]),
    (
        "react-native",
        &["@react-native-community/cli", "react-native-cli"],
    ),
    ("react-router", &["@react-router/dev"]),
    ("redocly", &["@redocly/cli"]),
    ("remix", &["@remix-run/dev"]),
    ("rsbuild", &["@rsbuild/core"]),
    ("rslib", &["@rslib/core"]),
    ("rspack", &["@rspack/cli"]),
    ("rstest", &["@rstest/core"]),
    ("run-p", &["npm-run-all", "npm-run-all2"]),
    ("run-s", &["npm-run-all", "npm-run-all2"]),
    ("sentry-cli", &["@sentry/cli"]),
    ("server-test", &["start-server-and-test"]),
    ("sls", &["serverless"]),
    ("start-test", &["start-server-and-test"]),
    ("stencil", &["@stencil/core"]),
    ("stryker", &["@stryker-mutator/core"]),
    ("svelte-kit", &["@sveltejs/kit"]),
    ("svelte-package", &["@sveltejs/package"]),
    ("svg-term", &["svg-term-cli"]),
    ("svgr", &["@svgr/cli"]),
    ("swc", &["@swc/cli"]),
    ("tailwindcss", &["@tailwindcss/cli"]),
    ("tauri", &["@tauri-apps/cli"]),
    ("tsc", &["typescript"]),
    ("tsgo", &["@typescript/native-preview"]),
    ("tsp", &["@typespec/compiler"]),
    ("tsr", &["@tanstack/router-cli"]),
    ("vp", &["vite-plus"]),
    ("vsce", &["@vscode/vsce"]),
    ("vue-cli-service", &["@vue/cli-service"]),
    ("wdio", &["@wdio/cli"]),
    ("webpack", &["webpack-cli"]),
    ("wtr", &["@web/test-runner"]),
];

/// The declared packages, by what can name them. Built once, because there are
/// far more words to look up than packages.
pub struct Index<'a> {
    deps: &'a [String],
    names: HashSet<&'a str>,
    commands: HashMap<String, Vec<&'a str>>,
}

impl<'a> Index<'a> {
    pub fn new(deps: &'a [String], packages: &Packages, root: &Path) -> Self {
        let mut commands: HashMap<String, Vec<&str>> = HashMap::new();
        for dep in deps {
            let mut add = |command: &str| {
                commands.entry(command.to_string()).or_default().push(dep);
            };
            add(dep);
            for (command, names) in COMMANDS {
                if names.contains(&dep.as_str()) {
                    add(command);
                }
            }
            if let Some(package) = packages.find(dep, root) {
                match package.manifest.get("bin") {
                    Some(bin) if bin.is_string() => add(command_name(dep)),
                    _ => keys(&package.manifest, "bin")
                        .iter()
                        .for_each(|name| add(name)),
                }
            }
        }
        Self {
            deps,
            names: deps.iter().map(String::as_str).collect(),
            commands,
        }
    }
}

pub struct Names<'a> {
    index: &'a Index<'a>,
    /// The tool that is being configured.
    tool: String,
    /// The packages that are for the tool, by their name.
    tool_deps: Vec<&'a str>,
    /// The names of the project's own scripts.
    pub scripts: Vec<String>,
    pub found: Vec<String>,
}

impl<'a> Names<'a> {
    pub fn new(index: &'a Index<'a>, tool: String) -> Self {
        let mut names = Self {
            index,
            tool: String::new(),
            tool_deps: Vec::new(),
            scripts: Vec::new(),
            found: Vec::new(),
        };
        names.set_tool(tool);
        names
    }

    pub fn set_tool(&mut self, tool: String) {
        if tool == self.tool {
            return;
        }
        self.tool_deps.clear();
        if tool.len() >= 3 {
            let deps = self.index.deps.iter().map(String::as_str);
            self.tool_deps
                .extend(deps.filter(|dep| dep.contains(&tool)));
        }
        self.tool = tool;
    }

    /// Adds the package of a specifier, if it is declared.
    pub fn add_package(&mut self, specifier: &str) {
        // `../node_modules/a/b` is `a`.
        let name = specifier
            .rsplit("node_modules/")
            .next()
            .unwrap_or(specifier);
        if let Some(name) = package_name(name) {
            if self.index.names.contains(name.as_str()) {
                self.add(&name);
            }
        }
    }

    /// Adds what a string in configuration names.
    pub fn add_literal(&mut self, text: &str) {
        if text.contains(char::is_whitespace) {
            self.add_command(text);
        } else {
            words(text).for_each(|word| self.add_package(word));
            self.add_short(text);
        }
    }

    /// Adds the packages in a command, both the ones it runs and those in its
    /// arguments.
    pub fn add_command(&mut self, text: &str) {
        let mut previous = "";
        let configured = self.tool.clone();
        for word in words(text) {
            let is_script = match previous {
                "run" => true,
                "yarn" | "pnpm" | "bun" | "npm" => self.scripts.iter().any(|name| name == word),
                _ => false,
            };
            if (previous, word) == ("nx", "format") {
                self.add_package("prettier");
            }
            if !is_script {
                self.add_package(word);
                self.add_short(word);
                if self.add_binary(word) {
                    // Its arguments can have short names.
                    self.set_tool(command_name(word).to_string());
                }
            }
            previous = word;
        }
        self.set_tool(configured);
    }

    /// Returns whether the word is the command of a declared package.
    fn add_binary(&mut self, word: &str) -> bool {
        let index = self.index;
        let Some(deps) = index.commands.get(command_name(word)) else {
            return false;
        };
        deps.iter().for_each(|dep| self.add(dep));
        true
    }

    /// Adds packages by the short names that tools allow: in the configuration
    /// of `eslint`, `a` can be `eslint-plugin-a`, `@a` can be `@a/eslint-plugin`
    /// and `@a/b` can be `@a/eslint-plugin-b`.
    pub fn add_short(&mut self, text: &str) {
        if self.tool_deps.is_empty() {
            return;
        }
        for word in words(text) {
            let word = word.to_lowercase();
            if word.len() < 2 || word == self.tool {
                continue;
            }
            for index in 0..self.tool_deps.len() {
                let dep = self.tool_deps[index];
                if is_short_for(&word, dep, &self.tool) {
                    self.add(dep);
                }
            }
        }
    }

    fn add(&mut self, dep: &str) {
        if !self.found.iter().any(|found| found == dep) {
            self.found.push(dep.to_string());
        }
    }
}

fn command_name(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

fn split_scope(name: &str) -> (&str, &str) {
    match name.strip_prefix('@') {
        Some(name) => name.split_once('/').unwrap_or((name, "")),
        None => ("", name),
    }
}

/// What packages for a tool call themselves.
const ROLES: &[&str] = &[
    "adapter",
    "config",
    "coverage",
    "environment",
    "filter",
    "formatter",
    "framework",
    "import",
    "launcher",
    "loader",
    "parser",
    "plugin",
    "preset",
    "processor",
    "reporter",
    "resolver",
    "rule",
    "runner",
    "sequencer",
    "service",
    "transform",
    "watch",
];

fn is_short_for(word: &str, dep: &str, tool: &str) -> bool {
    let (word_scope, word) = split_scope(word);
    let (dep_scope, name) = split_scope(dep);
    // `a/b` is a file of `a`.
    let word = word.split('/').next().unwrap_or(word);

    let name = match name.strip_prefix(tool) {
        Some(name) if dep_scope == word_scope => name.trim_start_matches('-'),
        // `@vitest/coverage-v8`, `@babel/preset-env`
        _ if dep_scope.contains(tool) && (word_scope.is_empty() || word_scope == dep_scope) => name,
        _ => return false,
    };
    if word.is_empty() {
        return !word_scope.is_empty() && (name.is_empty() || ROLES.contains(&name));
    }
    let mut parts: Vec<&str> = name.split('-').collect();
    loop {
        if parts.join("-") == word {
            return true;
        }
        if parts.first().is_some_and(|part| ROLES.contains(part)) {
            parts.remove(0);
        } else if parts.last().is_some_and(|part| ROLES.contains(part)) {
            parts.pop();
        } else {
            return false;
        }
    }
}

/// Splits text into what can be names or paths.
fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_alphanumeric() || "@/._~-".contains(c)))
        .map(|word| word.trim_matches('.').trim_end_matches('/'))
        .filter(|word| !word.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_names() {
        let cases = [
            ("react", "eslint-plugin-react", "eslint", true),
            ("@a", "@a/eslint-plugin", "eslint", true),
            ("@a/b", "@a/eslint-plugin-b", "eslint", true),
            ("chrome", "karma-chrome-launcher", "karma", true),
            ("v8", "@vitest/coverage-v8", "vitest", true),
            ("angular", "@commitlint/config-angular", "commitlint", true),
            ("jsdom", "jest-environment-jsdom", "jest", true),
            (
                "typescript",
                "eslint-import-resolver-typescript",
                "eslint",
                true,
            ),
            ("react", "eslint-plugin-react-hooks", "eslint", false),
            ("a", "@b/eslint-plugin-a", "eslint", false),
            ("eslint", "eslint", "eslint", false),
            ("typeahead/filename", "jest-watch-typeahead", "jest", true),
            ("@babel/flow", "@babel/preset-flow", "babel", true),
            (
                "@textlint-rule/a",
                "@textlint-rule/textlint-rule-a",
                "textlint",
                true,
            ),
            ("client", "@graphql-codegen/client-preset", "codegen", true),
            ("coverage", "@vitest/coverage-v8", "vitest", false),
        ];
        for (word, dep, tool, expected) in cases {
            assert_eq!(is_short_for(word, dep, tool), expected, "{word} {dep}");
        }
    }

    #[test]
    fn splits_words() {
        let text = "FOO=1 node --import=tsx ./node_modules/.bin/a \"@b/c:d\"; e.";
        let expected = [
            "FOO",
            "1",
            "node",
            "--import",
            "tsx",
            "/node_modules/.bin/a",
            "@b/c",
            "d",
            "e",
        ];
        assert_eq!(words(text).collect::<Vec<_>>(), expected);
    }
}
