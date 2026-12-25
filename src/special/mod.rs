//! Finds the packages used by configuration files.

use std::path::Path;

use serde_json::Value;

use crate::package::Packages;

mod bin;
mod eslint;
mod gatsby;
mod mocha;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Special {
    Bin,
    ESLint,
    Gatsby,
    Mocha,
}

impl Special {
    pub const ALL: &'static [Self] = &[Self::Bin, Self::ESLint, Self::Gatsby, Self::Mocha];

    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "bin" => Self::Bin,
            "eslint" => Self::ESLint,
            "gatsby" => Self::Gatsby,
            "mocha" => Self::Mocha,
            _ => return None,
        })
    }

    /// Returns package names. Files the tool doesn't use give none.
    pub fn parse(self, file: &File) -> Vec<String> {
        match self {
            Self::Bin => bin::parse(file),
            Self::ESLint => eslint::parse(file),
            Self::Gatsby => gatsby::parse(file),
            Self::Mocha => mocha::parse(file),
        }
    }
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
    pub fn has_dep(&self, name: &str) -> bool {
        self.deps.iter().any(|dep| dep == name)
    }

    /// Whether this is the `package.json` of the project itself.
    pub fn is_root_manifest(&self) -> bool {
        self.manifest.is_some() && self.path.parent() == Some(self.root)
    }
}

/// Whether specials may read this file at all. Most files aren't configuration.
pub fn is_candidate(name: &str) -> bool {
    matches!(
        name,
        "package.json" | ".travis.yml" | "gatsby-config.js" | "mocha.opts"
    ) || name.starts_with(".eslintrc")
        || name.starts_with(".mocharc.")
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
