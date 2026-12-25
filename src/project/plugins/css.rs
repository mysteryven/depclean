//! Tools for styles and icons.

use serde_json::Value;

use super::{is_internal, names, one_or_more, Input, Plugin, Project, PLUGIN};
use crate::{project::inputs::Kind, value::strings};

pub const POSTCSS: Plugin = Plugin {
    name: "postcss",
    enablers: &["postcss", "postcss-cli", "next", "@tailwindcss/postcss"],
    config: &[
        "package.json",
        "postcss.config.json",
        ".postcssrc",
        ".postcssrc.{json,ts,js,cjs,mjs,mts,cts,yaml,yml}",
        "postcss.config.{ts,js,cjs,mjs,mts,cts}",
    ],
    resolve_config: Some(|config, _| {
        let plugins: Vec<&str> = match config.get("plugins") {
            Some(Value::Object(plugins)) => {
                let plugins = plugins.iter();
                let plugins = plugins.filter(|(_, options)| **options != Value::Bool(false));
                plugins.map(|(name, _)| name.as_str()).collect()
            }
            plugins => names(plugins),
        };
        // Tailwind needs it, without a word about that in its `package.json`.
        let needs = |name| plugins.contains(&name);
        let base = needs("tailwindcss") || needs("@tailwindcss/postcss");
        let base = base.then(|| Input::package("postcss").optional(!needs("tailwindcss")));
        let syntax = ["parser", "syntax", "stringifier"].into_iter();
        let syntax = syntax.filter_map(|key| config.get(key)?.as_str());
        let modules = plugins.iter().copied().chain(syntax);
        modules.map(Input::module).chain(base).collect()
    }),
    ..PLUGIN
};

pub const PANDA_CSS: Plugin = Plugin {
    name: "panda-css",
    enablers: &["@pandacss/dev"],
    config: &["panda.config.{ts,js,mjs,cjs,mts,cts}"],
    resolve_config: Some(|config, file| {
        let presets = strings(config.get("presets")).into_iter();
        let mut inputs: Vec<Input> = presets.map(Input::module).collect();
        if let Some(system) = config.get("designSystem").and_then(Value::as_str) {
            let path = format!("{system}/panda/lib.json");
            let input = match is_internal(system) {
                true => Input::new(Kind::File, path),
                false => Input::package(path),
            };
            inputs.push(input.within(file.project.dir));
        }
        inputs.push(Input::package("postcss"));
        inputs
    }),
    ..PLUGIN
};

pub const SVGR: Plugin = Plugin {
    name: "svgr",
    enablers: &["@svgr/cli", "@svgr/core"],
    config: &[
        "package.json",
        ".svgrrc",
        ".config/svgrrc",
        ".svgrrc.{json,yaml,yml,js,ts,cjs,mjs}",
        "svgr.config.{js,ts,cjs,mjs}",
        ".config/svgrrc.{json,yaml,yml,js,ts,cjs,mjs}",
    ],
    resolve_config: Some(|config, _| {
        let plugins = config.get("plugins").map_or(&[][..], one_or_more).iter();
        plugins
            .filter_map(Value::as_str)
            .map(Input::package)
            .collect()
    }),
    ..PLUGIN
};

pub const UNOCSS: Plugin = Plugin {
    name: "unocss",
    enablers: &["unocss"],
    entry: &[
        "{uno,unocss}.config",
        "{uno,unocss}.config.{json,ts,mts,cts,js,mjs,cjs}",
    ],
    resolve: Some(|project| {
        let sheet = Input::new(Kind::Ignore("ignoreDependencies"), "uno.css");
        icon_sets(project).chain([sheet]).collect()
    }),
    ..PLUGIN
};

pub const ICONS: Plugin = Plugin {
    name: "unplugin-icons",
    enablers: &["unplugin-icons"],
    resolve: Some(|project| {
        let icons = Input::new(Kind::Ignore("ignoreUnresolved"), "~icons/.*");
        icon_sets(project).chain([icons]).collect()
    }),
    ..PLUGIN
};

/// Only the names of classes and virtual modules show which ones are in use.
fn icon_sets<'p>(project: &'p Project) -> impl Iterator<Item = Input> + 'p {
    let kinds = ["dependencies", "devDependencies"].into_iter();
    let names = kinds.flat_map(|kind| project.listed(kind));
    let names = names.filter(|name| name == "@iconify/json" || name.starts_with("@iconify-json/"));
    names.map(Input::package)
}
