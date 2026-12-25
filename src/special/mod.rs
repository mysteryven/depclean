//! Finds the packages used by configuration files.

use std::{fs, path::Path};

use serde_json::Value;

use crate::{package::Packages, value::parse_config};

mod babel;
mod bin;
mod eslint;
mod gatsby;
mod gulp;
mod jest;
mod karma;
mod manifest;
mod mocha;
mod modern;
mod tools;
mod webpack;

/// Returns package names. Files the tool doesn't use give none.
pub type Special = fn(&File) -> Vec<String>;

/// The first ones have the names that depcheck uses.
pub const SPECIALS: &[(&str, Special)] = &[
    ("babel", babel::parse),
    ("bin", bin::parse),
    ("commitizen", manifest::commitizen),
    ("eslint", eslint::parse),
    ("feross-standard", manifest::feross_standard),
    ("gatsby", gatsby::parse),
    ("gulp-load-plugins", gulp::parse),
    ("husky", manifest::husky),
    ("istanbul", tools::istanbul),
    ("jest", jest::parse),
    ("karma", karma::parse),
    ("lint-staged", manifest::lint_staged),
    ("mocha", mocha::parse),
    ("prettier", manifest::prettier),
    ("react17", manifest::react17),
    ("serverless", tools::serverless),
    ("tslint", tools::tslint),
    ("ttypescript", tools::ttypescript),
    ("webpack", webpack::parse),
    // depcheck doesn't have these.
    ("commitlint", modern::commitlint),
    ("eslint-flat", modern::eslint_flat),
    ("postcss", modern::postcss),
    ("prettier-config", modern::prettier),
    ("semantic-release", modern::semantic_release),
    ("stylelint", modern::stylelint),
    ("vitest", modern::vitest),
];

pub fn by_name(name: &str) -> Option<Special> {
    let special = SPECIALS.iter().find(|(special, _)| *special == name);
    special.map(|(_, special)| *special)
}

/// A file that may be a configuration file.
pub struct File<'a> {
    pub path: &'a Path,
    pub name: &'a str,
    pub root: &'a Path,
    pub source: &'a str,
    /// The content of `package.json`, if this is one.
    pub manifest: Option<&'a Value>,
    /// The commands in `package.json` or `.travis.yml`.
    pub scripts: &'a [String],
    pub deps: &'a [String],
    pub packages: &'a Packages,
}

impl File<'_> {
    /// Reads the file as configuration.
    pub fn config(&self) -> Option<Value> {
        parse_config(self.path, self.source)
    }

    pub fn has_dep(&self, name: &str) -> bool {
        self.deps.iter().any(|dep| dep == name)
    }

    /// Reads the configuration that a script passes to a command, as in
    /// `eslint --config a.json`.
    pub fn script_config(&self, command: &str, options: &[&str]) -> Option<Value> {
        let mut scripts = self.scripts.iter();
        let script =
            scripts.find(|script| script.split_whitespace().any(|word| word == command))?;
        let mut commands = script.split("&&");
        let mut words = commands
            .find(|text| text.starts_with(command))?
            .split_whitespace();
        words.find(|word| options.contains(word))?;
        let path = self.root.join(words.next()?);
        parse_config(&path, &fs::read_to_string(&path).ok()?)
    }

    /// Whether this is the `package.json` of the project itself.
    pub fn is_root_manifest(&self) -> bool {
        self.manifest.is_some() && self.path.parent() == Some(self.root)
    }
}

/// Whether specials may read this file at all. Most files aren't configuration.
pub fn is_candidate(name: &str) -> bool {
    const NAMES: &[&str] = &[
        ".travis.yml",
        "gatsby-config.js",
        "gulpfile.babel.js",
        "gulpfile.js",
        "karma.conf.js",
        "karma.conf.ts",
        "mocha.opts",
        "nyc.config.js",
        "package.json",
        "serverless.yml",
    ];
    const PREFIXES: &[&str] = &[
        ".babelrc",
        ".eslintrc",
        ".mocharc.",
        ".nycrc",
        "babel.config.",
        "tslint.",
    ];
    NAMES.contains(&name)
        || PREFIXES.iter().any(|prefix| name.starts_with(prefix))
        || jest::is_config(name)
        || modern::is_config(name)
        || tools::is_tsconfig(name)
        || webpack::is_config(name)
}

/// The commands a file runs.
pub fn scripts(name: &str, source: &str, manifest: Option<&Value>) -> Vec<String> {
    const TRAVIS_COMMANDS: &[&str] = &[
        "before_install",
        "install",
        "before_script",
        "script",
        "before_cache",
        "after_success",
        "after_failure",
        "before_deploy",
        "after_deploy",
        "after_script",
    ];
    if let Some(Value::Object(scripts)) = manifest.and_then(|manifest| manifest.get("scripts")) {
        let scripts = scripts.values().filter_map(Value::as_str);
        return scripts.map(String::from).collect();
    }
    if name == ".travis.yml" {
        let config = crate::value::parse_yaml(source).unwrap_or_default();
        return TRAVIS_COMMANDS
            .iter()
            .flat_map(|command| crate::value::strings(config.get(command)))
            .map(String::from)
            .collect();
    }
    Vec::new()
}
