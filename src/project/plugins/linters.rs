//! Tools that check code.

use std::path::Path;

use serde_json::Value;

use super::{
    ast, cosmiconfig, eslint, is_internal, items, major, module_or_package, names, ConfigFile,
    FromProgram, Input, Plugin,
};
use crate::{package::keys, project::path::join, value::strings};

const BIOME_FILES: &[&str] = &["biome.json", "biome.jsonc", ".biome.json", ".biome.jsonc"];

/// See https://biomejs.dev/reference/configuration/#extends.
pub const BIOME: Plugin = Plugin {
    name: "biome",
    enablers: &["@biomejs/biome"],
    config: BIOME_FILES,
    resolve_config: Some(|config, file| {
        let extended = strings(config.get("extends")).into_iter();
        let extended = extended.map(|name| match name {
            // The configuration at the root.
            "//" => {
                let files = BIOME_FILES.iter();
                let mut files = files.map(|name| join(file.project.root, name));
                let path = files.find(|path| Path::new(path).is_file());
                Input::config("biome", path.unwrap_or_default())
            }
            name => Input::config("biome", name),
        });
        extended.filter(|input| !input.name.is_empty()).collect()
    }),
    ..super::PLUGIN
};

/// See https://cspell.org/docs/Configuration.
pub const CSPELL: Plugin = Plugin {
    name: "cspell",
    enablers: &["cspell"],
    config: &[
        "package.json",
        "{,.config/}{.,}cspell.config.{js,cjs,mjs,ts,cts,mts,json,jsonc,yaml,yml,toml}",
        "{.,}cspell.{jsonc,yaml,yml}",
        "{,.vscode/,.config/}{.c,c}{s,S}pell.json",
        ".config/{.,}cspell.jsonc",
        ".config/cspell.{yaml,yml}",
    ],
    resolve_config: Some(|config, _| {
        let imported = strings(config.get("import")).into_iter();
        imported.map(Input::module).collect()
    }),
    ..super::PLUGIN
};

/// See https://github.com/ember-template-lint/ember-template-lint/blob/master/docs/configuration.md.
pub const EMBER_TEMPLATE_LINT: Plugin = Plugin {
    name: "ember-template-lint",
    enablers: &["ember-template-lint"],
    config: &[".template-lintrc.{js,cjs,mjs}"],
    resolve_program: Some(|program, _| {
        let plugins = ast::collect_values(program, "plugins").into_iter();
        FromProgram::complete(plugins.map(Input::module).collect())
    }),
    ..super::PLUGIN
};

/// See https://linthtml.vercel.app/user-guide/configuration.
pub const LINTHTML: Plugin = Plugin {
    name: "linthtml",
    enablers: &["@linthtml/linthtml"],
    manifest_key: Some("linthtmlConfig"),
    config: &["package.json", cosmiconfig!("linthtml")],
    resolve_config: Some(|config, _| {
        let lists = ["extends", "plugins"].into_iter();
        let names = lists.flat_map(|key| strings(config.get(key)));
        names.map(Input::module).collect()
    }),
    ..super::PLUGIN
};

/// See https://npmpackagejsonlint.org/docs/configuration.
pub const NPM_PACKAGE_JSON_LINT: Plugin = Plugin {
    name: "npm-package-json-lint",
    enablers: &["npm-package-json-lint"],
    manifest_key: Some("npmpackagejsonlint"),
    config: &["package.json", cosmiconfig!("npmpackagejsonlint")],
    resolve_config: Some(|config, file| {
        let extended = strings(config.get("extends")).into_iter();
        let extended = extended.map(|name| match name.starts_with("./") {
            true => Input::module(name).within(file.project.dir),
            false => module_or_package(name),
        });
        extended.collect()
    }),
    ..super::PLUGIN
};

/// See https://oxc.rs/docs/guide/usage/linter/config.html.
pub const OXLINT: Plugin = Plugin {
    name: "oxlint",
    enablers: &["oxlint", "vite-plus"],
    config: &[".oxlintrc.{json,jsonc}", "oxlint.config.{ts,mts}"],
    resolve_config: Some(find_in_oxlint),
    ..super::PLUGIN
};

pub fn find_in_oxlint(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let mut inputs = Vec::new();
    for extended in items(config.get("extends")) {
        match extended {
            Value::String(path) => {
                inputs.push(Input::config("oxlint", join(file.dir(), path)));
            }
            config => inputs.extend(find_in_oxlint(config, file)),
        }
    }
    for config in [config].into_iter().chain(items(config.get("overrides"))) {
        let plugins = items(config.get("jsPlugins")).iter();
        let plugins = plugins.filter_map(|plugin| match plugin {
            Value::String(name) => Some(name.as_str()),
            plugin => plugin.get("specifier")?.as_str(),
        });
        inputs.extend(plugins.map(|name| match is_internal(name) {
            true => super::file(join(file.dir(), name)),
            false => Input::package(name),
        }));
        let resolvers = eslint::find_resolvers(config.get("settings")).into_iter();
        inputs.extend(resolvers.map(|input| input.optional(true)));
    }
    if config.pointer("/options/typeAware") == Some(&Value::Bool(true)) {
        inputs.push(Input::package("tsrs").optional(true));
    }
    inputs
}

/// See https://github.com/ai/size-limit#config.
pub const SIZE_LIMIT: Plugin = Plugin {
    name: "size-limit",
    enablers: &["size-limit"],
    entry: &[
        ".size-limit",
        ".size-limit.{json,ts,js,cjs,mjs,mts,cts}",
        "size-limit.config.{ts,js,cjs,mjs,mts,cts}",
    ],
    resolve: Some(|project| {
        let kinds = ["dependencies", "devDependencies"].into_iter();
        let names = kinds.flat_map(|kind| keys(project.manifest, kind));
        let plugins = names.filter(|name| name.starts_with("@size-limit/"));
        plugins.map(Input::package).collect()
    }),
    ..super::PLUGIN
};

/// See https://stylelint.io/user-guide/configure.
pub const STYLELINT: Plugin = Plugin {
    name: "stylelint",
    enablers: &["stylelint"],
    config: &["package.json", cosmiconfig!("stylelint")],
    resolve_config: Some(|config, _| find_in_stylelint(config)),
    ..super::PLUGIN
};

fn find_in_stylelint(config: &Value) -> Vec<Input> {
    let mut inputs = Vec::new();
    for name in strings(config.get("extends")) {
        inputs.extend([Input::module(name), Input::config("stylelint", name)]);
    }
    let mut used = strings(config.get("plugins"));
    used.extend(match config.get("processors") {
        processors @ Some(Value::Array(_)) => names(processors),
        processor => strings(processor),
    });
    used.extend(config.get("customSyntax").and_then(Value::as_str));
    inputs.extend(used.into_iter().map(Input::module));
    let objects = match config.get("extends") {
        Some(Value::Array(extended)) => extended.as_slice(),
        Some(extended) => std::slice::from_ref(extended),
        None => &[],
    };
    let nested = objects.iter().chain(items(config.get("overrides")));
    let nested = nested.filter(|config| config.is_object());
    inputs.extend(nested.flat_map(find_in_stylelint));
    inputs
}

/// See https://github.com/xojs/xo#config. Since version 1 its configuration is
/// like a flat one of ESLint.
pub const XO: Plugin = Plugin {
    name: "xo",
    enablers: &["xo"],
    config: &[
        "package.json",
        ".xo-config",
        ".xo-config.{js,cjs,json}",
        "xo.config.{js,cjs,mjs,ts,cts,mts}",
    ],
    resolve_config: Some(|config, file| match is_flat(file) {
        true => Vec::new(),
        false => eslint::find_dependencies(config),
    }),
    resolve_program: Some(|program, file| FromProgram {
        inputs: match is_flat(file) {
            true => eslint::find_in_flat(program, file),
            false => Vec::new(),
        },
        is_complete: is_flat(file),
    }),
    ..super::PLUGIN
};

fn is_flat(file: &ConfigFile) -> bool {
    major(file.project.manifest, "xo").is_none_or(|version| version >= 1)
}
