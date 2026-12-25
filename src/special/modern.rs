//! Tools that depcheck doesn't know. Any declared package that their
//! configuration names counts as used, so these never report one as missing.

use serde_json::Value;

use super::File;
use crate::package::package_name;

struct Tool {
    /// How the names of its configuration files start.
    files: &'static [&'static str],
    /// Its property in `package.json`.
    property: Option<&'static str>,
    /// What short names leave out.
    prefixes: &'static [&'static str],
    /// Whether the keys of objects can be packages.
    has_keys: bool,
}

const COMMITLINT: Tool = Tool {
    files: &[".commitlintrc", "commitlint.config."],
    property: Some("commitlint"),
    prefixes: &[
        "@commitlint/config-",
        "commitlint-config-",
        "commitlint-plugin-",
    ],
    has_keys: false,
};
const POSTCSS: Tool = Tool {
    files: &[".postcssrc", "postcss.config."],
    property: Some("postcss"),
    prefixes: &[],
    has_keys: true,
};
const PRETTIER: Tool = Tool {
    files: &[".prettierrc", "prettier.config."],
    property: Some("prettier"),
    prefixes: &[],
    has_keys: false,
};
const SEMANTIC_RELEASE: Tool = Tool {
    files: &[".releaserc", "release.config."],
    property: Some("release"),
    prefixes: &[],
    has_keys: false,
};
const STYLELINT: Tool = Tool {
    files: &[".stylelintrc", "stylelint.config."],
    property: Some("stylelint"),
    prefixes: &[],
    has_keys: false,
};
const VITEST: Tool = Tool {
    files: &["vite.config.", "vitest.config.", "vitest.workspace."],
    property: None,
    prefixes: &["@vitest/coverage-", "vitest-environment-"],
    has_keys: false,
};
const TOOLS: &[&Tool] = &[
    &COMMITLINT,
    &POSTCSS,
    &PRETTIER,
    &SEMANTIC_RELEASE,
    &STYLELINT,
    &VITEST,
];

pub fn is_config(name: &str) -> bool {
    is_eslint_config(name) || TOOLS.iter().any(|tool| tool.is_config(name))
}

fn is_eslint_config(name: &str) -> bool {
    name.starts_with("eslint.config.")
}

pub fn commitlint(file: &File) -> Vec<String> {
    COMMITLINT.parse(file)
}

pub fn postcss(file: &File) -> Vec<String> {
    POSTCSS.parse(file)
}

pub fn prettier(file: &File) -> Vec<String> {
    PRETTIER.parse(file)
}

pub fn semantic_release(file: &File) -> Vec<String> {
    SEMANTIC_RELEASE.parse(file)
}

pub fn stylelint(file: &File) -> Vec<String> {
    STYLELINT.parse(file)
}

pub fn vitest(file: &File) -> Vec<String> {
    VITEST.parse(file)
}

/// Plugins are imported in `eslint.config.js`, but resolvers can be named.
pub fn eslint_flat(file: &File) -> Vec<String> {
    let config = file.config().filter(|_| is_eslint_config(file.name));
    let configs = match config {
        Some(Value::Array(configs)) => configs,
        config => config.into_iter().collect(),
    };
    let mut found = Vec::new();
    for config in &configs {
        for setting in ["/settings/import~1resolver", "/settings/import-x~1resolver"] {
            let mut names = Vec::new();
            if let Some(resolvers) = config.pointer(setting) {
                collect_names(resolvers, true, &mut names);
            }
            for name in names {
                found.extend([name.to_string(), format!("eslint-import-resolver-{name}")]);
            }
        }
    }
    found.retain(|name| file.has_dep(name));
    found
}

impl Tool {
    fn is_config(&self, name: &str) -> bool {
        self.files.iter().any(|start| name.starts_with(start))
    }

    fn parse(&self, file: &File) -> Vec<String> {
        let config = if self.is_config(file.name) {
            file.config()
        } else {
            let manifest = file.manifest.filter(|_| file.is_root_manifest());
            manifest.and_then(|manifest| manifest.get(self.property?).cloned())
        };
        let mut names = Vec::new();
        if let Some(config) = &config {
            collect_names(config, self.has_keys, &mut names);
        }
        let expand = |name: &&str| {
            let short = self.prefixes.iter().map(|prefix| format!("{prefix}{name}"));
            package_name(name)
                .into_iter()
                .chain(short)
                .collect::<Vec<_>>()
        };
        let packages = names.iter().flat_map(expand);
        packages.filter(|name| file.has_dep(name)).collect()
    }
}

fn collect_names<'a>(value: &'a Value, has_keys: bool, names: &mut Vec<&'a str>) {
    match value {
        Value::String(name) => names.push(name),
        Value::Array(items) => {
            for item in items {
                collect_names(item, has_keys, names);
            }
        }
        Value::Object(map) => {
            for (key, value) in map {
                if has_keys {
                    names.push(key);
                }
                collect_names(value, has_keys, names);
            }
        }
        _ => {}
    }
}
