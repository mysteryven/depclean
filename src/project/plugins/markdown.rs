//! Tools that check prose.

use serde_json::Value;

use super::{file, is_internal, items, lists, module_or_package, names, Input, Plugin};
use crate::{project::path::is_in_node_modules, value::strings};

/// See https://github.com/igorshubovych/markdownlint-cli#configuration.
pub const MARKDOWNLINT: Plugin = Plugin {
    name: "markdownlint",
    enablers: &["markdownlint-cli", "markdownlint-cli2"],
    config: &[
        ".markdownlint-cli2.{jsonc,yaml,cjs,mjs}",
        ".markdownlint.{json,jsonc,yaml,yml,cjs,mjs}",
    ],
    resolve_config: Some(|config, _| {
        let extended = [config.get("extends"), config.pointer("/config/extends")];
        let extended = extended.into_iter().flatten().filter_map(Value::as_str);
        let rules = items(config.get("customRules"));
        let rules = rules.iter().flat_map(|rule| strings(Some(rule)));
        let lists = ["markdownItPlugins", "outputFormatters"].into_iter();
        let lists = lists.flat_map(|key| items(config.get(key)));
        let lists = lists.filter_map(|item| item.get(0)?.as_str());
        let used = extended.chain(rules).chain(lists);
        let is_bundled = |name: &str| {
            name.starts_with("markdownlint/style/") || name == "markdownlint-cli2-formatter-default"
        };
        let used = used.filter(|name| !is_bundled(name));
        used.map(module_or_package).collect()
    }),
    ..super::PLUGIN
};

/// See https://github.com/remcohaszing/mdxlint.
pub const MDXLINT: Plugin = Plugin {
    name: "mdxlint",
    enablers: &["mdxlint"],
    config: &[
        ".mdxlintrc",
        ".mdxlintrc.{json,js,cjs,mjs,yml,yaml}",
        "package.json",
    ],
    resolve_config: Some(|config, _| {
        let plugins = names(config.get("plugins")).into_iter();
        let plugins = plugins.map(|name| {
            let (scope, id) = split_scope(name);
            let is_full = id.starts_with("remark-") || id.starts_with("mdxlint-");
            match is_full || is_internal(name) || is_in_node_modules(name) {
                true => module_or_package(name),
                false => Input::package(format!("{scope}remark-{id}")),
            }
        });
        plugins.collect()
    }),
    ..super::PLUGIN
};

/// See https://github.com/remarkjs/remark/tree/main/packages/remark-cli.
pub const REMARK: Plugin = Plugin {
    name: "remark",
    enablers: &["remark-cli"],
    manifest_key: Some("remarkConfig"),
    config: &[
        "package.json",
        ".remarkrc",
        ".remarkrc.{json,js,cjs,mjs,yml,yaml}",
    ],
    resolve_config: Some(|config, file| {
        let plugins = names(config.get("plugins")).into_iter();
        let plugins = plugins.map(|name| remark_plugin(name, file.project.manifest));
        plugins.map(|name| module_or_package(&name)).collect()
    }),
    ..super::PLUGIN
};

/// `toc` is `remark-toc`, if that is listed or nothing is.
pub fn remark_plugin(name: &str, manifest: &Value) -> String {
    const PREFIX: &str = "remark-";
    let parts: Vec<&str> = name.split('/').collect();
    let candidate = match parts[..] {
        _ if is_internal(name) => return name.to_string(),
        [scope] if scope.starts_with('@') => return format!("{scope}/{PREFIX}"),
        [scope, rest] if scope.starts_with('@') && !rest.starts_with(PREFIX) => {
            format!("{scope}/{PREFIX}{rest}")
        }
        [rest] if !rest.starts_with(PREFIX) => format!("{PREFIX}{rest}"),
        _ => return name.to_string(),
    };
    match !lists(manifest, &candidate) && lists(manifest, name) {
        true => name.to_string(),
        false => candidate,
    }
}

/// See https://textlint.org/docs/configuring.
pub const TEXTLINT: Plugin = Plugin {
    name: "textlint",
    enablers: &["textlint"],
    config: &[
        "package.json",
        ".textlintrc",
        ".textlintrc.{json,yaml,yml,js,cjs}",
    ],
    resolve_config: Some(|config, file| {
        let is_used = |value: &Value| !matches!(value, Value::Null | Value::Bool(false));
        let keys = |key: &str, is_used: &dyn Fn(&Value) -> bool| -> Vec<String> {
            match config.get(key) {
                Some(Value::Object(map)) => {
                    let used = map.iter().filter(|(_, value)| is_used(value));
                    used.map(|(name, _)| name.clone()).collect()
                }
                list => names(list).into_iter().map(String::from).collect(),
            }
        };
        let used = [
            ("textlint-rule-", keys("rules", &is_used)),
            ("textlint-filter-rule-", keys("filters", &|_| true)),
            ("textlint-plugin-", keys("plugins", &|_| true)),
        ];
        let used = used.iter().flat_map(|(prefix, names)| {
            let names = names.iter();
            names.map(|name| textlint_name(prefix, name, file.project.manifest))
        });
        used.map(|input| input.within(file.project.dir)).collect()
    }),
    ..super::PLUGIN
};

/// What the short name of a rule or plugin of textlint stands for.
pub fn textlint_name(prefix: &str, name: &str, manifest: &Value) -> Input {
    const PRESET: &str = "textlint-rule-preset-";
    if is_internal(name) {
        return file(name);
    }
    let (scope, id) = split_scope(name);
    let short = id.strip_prefix("preset-");
    let is_preset = short.is_some() || id.starts_with(PRESET);
    let (prefix, id) = match prefix == "textlint-rule-" && is_preset {
        true => (PRESET, short.unwrap_or(id)),
        false => (prefix, id),
    };
    let full = match id.starts_with(prefix) {
        true => format!("{scope}{id}"),
        false => format!("{scope}{prefix}{id}"),
    };
    let short = format!("{scope}{id}");
    let mut candidates = [&full, &short, name].map(String::from).into_iter();
    let listed = candidates.find(|name| lists(manifest, name));
    Input::package(listed.unwrap_or(full))
}

/// Splits `@a/b` into `@a/` and `b`.
fn split_scope(name: &str) -> (&str, &str) {
    let start = match name.starts_with('@') {
        true => name.find('/').map_or(0, |index| index + 1),
        false => 0,
    };
    name.split_at(start)
}
