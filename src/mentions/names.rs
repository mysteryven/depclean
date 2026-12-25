//! Matches text with the declared packages.

use std::path::Path;

use crate::package::{keys, package_name, Packages};

/// Commands of packages that have another name. This is for projects that aren't
/// installed. Otherwise the packages say which commands they have.
const COMMANDS: &[(&str, &[&str])] = &[
    ("babel", &["@babel/cli"]),
    ("babel-node", &["@babel/node"]),
    ("biome", &["@biomejs/biome"]),
    ("cap", &["@capacitor/cli"]),
    ("changeset", &["@changesets/cli"]),
    ("commitlint", &["@commitlint/cli"]),
    ("docusaurus", &["@docusaurus/core"]),
    ("eleventy", &["@11ty/eleventy"]),
    ("ember", &["ember-cli"]),
    ("formatjs", &["@formatjs/cli"]),
    ("graphql-codegen", &["@graphql-codegen/cli"]),
    ("ladle", &["@ladle/react"]),
    ("lingui", &["@lingui/cli"]),
    ("markdownlint", &["markdownlint-cli"]),
    ("nest", &["@nestjs/cli"]),
    ("ng", &["@angular/cli"]),
    ("nuxi", &["nuxt"]),
    ("panda", &["@pandacss/dev"]),
    ("playwright", &["@playwright/test"]),
    ("react-native", &["@react-native-community/cli"]),
    ("react-router", &["@react-router/dev"]),
    ("redocly", &["@redocly/cli"]),
    ("remix", &["@remix-run/dev"]),
    ("rsbuild", &["@rsbuild/core"]),
    ("rslib", &["@rslib/core"]),
    ("rspack", &["@rspack/cli"]),
    ("rstest", &["@rstest/core"]),
    ("sentry-cli", &["@sentry/cli"]),
    ("stencil", &["@stencil/core"]),
    ("stryker", &["@stryker-mutator/core"]),
    ("svelte-kit", &["@sveltejs/kit"]),
    ("svgr", &["@svgr/cli"]),
    ("swc", &["@swc/cli"]),
    ("tailwindcss", &["@tailwindcss/cli"]),
    ("tauri", &["@tauri-apps/cli"]),
    ("tsc", &["typescript"]),
    ("tsgo", &["@typescript/native-preview"]),
    ("tsr", &["@tanstack/router-cli"]),
    ("vue-cli-service", &["@vue/cli-service"]),
    ("wdio", &["@wdio/cli"]),
    ("webpack", &["webpack-cli"]),
    ("wtr", &["@web/test-runner"]),
];

pub struct Names<'a> {
    deps: &'a [String],
    packages: &'a Packages,
    root: &'a Path,
    /// The tool that is being configured.
    pub tool: String,
    /// The names of the project's own scripts.
    pub scripts: Vec<String>,
    pub found: Vec<String>,
}

impl<'a> Names<'a> {
    pub fn new(deps: &'a [String], packages: &'a Packages, root: &'a Path, tool: String) -> Self {
        Self {
            deps,
            packages,
            root,
            tool,
            scripts: Vec::new(),
            found: Vec::new(),
        }
    }

    /// Adds the package of a specifier, if it is declared.
    pub fn add_package(&mut self, specifier: &str) {
        // `../node_modules/a/b` is `a`.
        let name = specifier
            .rsplit("node_modules/")
            .next()
            .unwrap_or(specifier);
        if let Some(name) = package_name(name) {
            self.add_if(|dep| *dep == name);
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
            if !is_script {
                self.add_package(word);
                self.add_short(word);
                if self.add_binary(word) {
                    // Its arguments can have short names.
                    self.tool = command_name(word).to_string();
                }
            }
            previous = word;
        }
        self.tool = configured;
    }

    /// Returns whether the word is the command of a declared package.
    fn add_binary(&mut self, word: &str) -> bool {
        let command = command_name(word);
        let known = COMMANDS.iter().find(|(name, _)| *name == command);
        let known = known.map_or(&[][..], |(_, packages)| packages);
        let (packages, root) = (self.packages, self.root);
        let is_command = |dep: &String| {
            dep == command
                || known.contains(&dep.as_str())
                || packages.find(dep, root).is_some_and(|package| {
                    match package.manifest.get("bin") {
                        Some(bin) if bin.is_string() => dep.rsplit('/').next() == Some(command),
                        _ => keys(&package.manifest, "bin")
                            .iter()
                            .any(|name| name == command),
                    }
                })
        };
        self.add_if(is_command);
        self.deps.iter().any(is_command)
    }

    /// Adds packages by the short names that tools allow: in the configuration
    /// of `eslint`, `a` can be `eslint-plugin-a`, `@a` can be `@a/eslint-plugin`
    /// and `@a/b` can be `@a/eslint-plugin-b`.
    pub fn add_short(&mut self, text: &str) {
        let tool = self.tool.clone();
        if tool.len() < 3 {
            return;
        }
        for word in words(text) {
            let word = word.to_lowercase();
            if word.len() < 2 || word == tool {
                continue;
            }
            self.add_if(|dep| is_short_for(&word, dep, &tool));
        }
    }

    fn add_if(&mut self, is_used: impl Fn(&String) -> bool) {
        for dep in self.deps {
            if !self.found.contains(dep) && is_used(dep) {
                self.found.push(dep.clone());
            }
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
