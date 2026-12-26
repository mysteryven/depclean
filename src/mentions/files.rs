//! Which files can mention packages.

use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The `package.json` of the project.
    Manifest,
    /// Configuration in JavaScript or TypeScript.
    Script,
    /// Part of a package with configuration of ESLint for others.
    EslintConfig,
    /// JSON, YAML, TOML and shell scripts.
    Data,
    TsConfig,
    Style,
    /// Files with imports between their markup.
    Markup,
}

/// These list packages without using them.
const LISTS: &[&str] = &[
    ".depcheckrc",
    ".npmrc",
    ".ncurc",
    ".package-lock",
    ".pnp",
    ".renovaterc",
    ".syncpackrc",
    "bun.lock",
    "composer.",
    "deno.lock",
    "dependabot.",
    "knip.",
    ".knip",
    "npm-shrinkwrap.",
    "package-lock.",
    "pnpm-lock.",
    "pnpm-workspace.",
    "renovate.",
    "yarn.lock",
];

/// Configuration without `config` in its name.
const CONFIGURATION: &[&str] = &[
    "angular.json",
    "app.json",
    "ember-cli-build.js",
    "gridsome.server.js",
    "gruntfile.js",
    "gulpfile.babel.js",
    "gulpfile.js",
    "nx.json",
    "project.json",
    "turbo.json",
];

impl Kind {
    pub fn of(path: &Path, root: &Path) -> Option<Self> {
        let name = path.file_name()?.to_str()?.to_lowercase();
        let dir = path.strip_prefix(root).ok()?.parent()?;
        let is_root = dir.as_os_str().is_empty();
        if name == "package.json" {
            return is_root.then_some(Self::Manifest);
        }
        if LISTS.iter().any(|list| name.starts_with(list)) {
            return None;
        }
        let is_hidden = name.starts_with('.')
            || dir
                .iter()
                .any(|part| part.to_string_lossy().starts_with('.'));
        let is_configuration = is_hidden
            || [".config.", ".conf.", ".workspace."]
                .iter()
                .any(|part| name.contains(part))
            || CONFIGURATION.contains(&name.as_str())
            || name.starts_with("webpack.");
        let extension = match name.rsplit_once('.') {
            Some((start, extension)) if !start.is_empty() => extension,
            _ => "",
        };
        match extension {
            "json" | "jsonc" if name.starts_with("tsconfig") || name.contains(".tsconfig.") => {
                Some(Self::TsConfig)
            }
            "json" | "jsonc" | "json5" | "yml" | "yaml" | "toml" => {
                (is_root || is_configuration).then_some(Self::Data)
            }
            "js" | "mjs" | "cjs" | "jsx" | "ts" | "mts" | "cts" | "tsx" => {
                if is_configuration {
                    return Some(Self::Script);
                }
                let package = root.file_name()?.to_str()?;
                let is_shared = ["eslint-config", "config-eslint"]
                    .iter()
                    .any(|name| package.contains(name));
                (is_shared || package == "eslint").then_some(Self::EslintConfig)
            }
            "css" | "pcss" | "postcss" | "less" | "scss" | "sass" | "styl" => Some(Self::Style),
            "astro" | "gjs" | "gts" | "html" | "marko" | "mdx" | "svelte" | "tsrx" | "vue" => {
                Some(Self::Markup)
            }
            // Native modules of React Native are only linked.
            "gradle" | "pbxproj" => Some(Self::Data),
            "sh" | "bash" | "schema" => (is_root || is_hidden).then_some(Self::Data),
            "" => {
                let is_known = matches!(
                    name.as_str(),
                    "dockerfile" | "makefile" | "justfile" | "podfile" | "procfile"
                );
                (is_hidden || is_known).then_some(Self::Data)
            }
            _ if name.starts_with('.') => Some(Self::Data),
            _ => None,
        }
    }
}

/// The tool that the name of a configuration file starts with: `babel` for
/// `.babelrc.json` and `babel.config.js`.
pub fn tool(path: &Path) -> String {
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    let name = name.trim_start_matches('.');
    let tool = name.split('.').next().unwrap_or(name);
    tool.strip_suffix("rc").unwrap_or(tool).to_string()
}

const LANGUAGES: &[(&str, &[&str])] = &[
    ("less", &["less"]),
    ("pug", &["pug"]),
    ("sass", &["sass", "sass-embedded", "node-sass"]),
    ("scss", &["sass", "sass-embedded", "node-sass"]),
    ("styl", &["stylus"]),
    ("stylus", &["stylus"]),
    (
        "tsrx",
        &[
            "@tsrx/preact",
            "@tsrx/react",
            "@tsrx/ripple",
            "@tsrx/solid",
            "@tsrx/vue",
        ],
    ),
];

/// The languages that a package compiles.
pub fn languages_of(package: &str) -> impl Iterator<Item = &'static str> + '_ {
    let found = LANGUAGES
        .iter()
        .filter(move |(_, packages)| packages.contains(&package));
    found.map(|(language, _)| *language)
}

/// The packages that compile a language.
pub fn compilers_of(language: &str) -> impl Iterator<Item = &'static str> {
    let found = LANGUAGES.iter().find(|(name, _)| *name == language);
    found
        .into_iter()
        .flat_map(|(_, packages)| packages.iter().copied())
}

/// The packages that compile a file, though nothing names them.
pub fn compilers(path: &Path, source: &str) -> Vec<&'static str> {
    // Tools such as webpack load it for `webpack.config.babel.js`.
    if path.to_string_lossy().ends_with(".babel.js") {
        return vec!["@babel/register", "babel-register"];
    }
    let extension = path.extension().unwrap_or_default().to_string_lossy();
    let is_used = |language: &str| match extension.as_ref() {
        // `<style lang="scss">`
        "astro" | "html" | "svelte" | "vue" => ['"', '\'']
            .iter()
            .any(|quote| source.contains(&format!("lang={quote}{language}{quote}"))),
        extension => extension == language,
    };
    LANGUAGES
        .iter()
        .filter(|(language, _)| is_used(language))
        .flat_map(|(_, packages)| packages.iter().copied())
        .collect()
}
