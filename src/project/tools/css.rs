//! Tools for styles and icons.

use serde_json::Value;

use super::{is_internal, names, one_or_more, ConfigFile, Input, Project};
use crate::{project::inputs::Kind, value::strings};

pub fn postcss(config: &Value, _: &ConfigFile) -> Vec<Input> {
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
}

pub fn panda_css(config: &Value, file: &ConfigFile) -> Vec<Input> {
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
}

pub fn svgr(config: &Value, _: &ConfigFile) -> Vec<Input> {
    let plugins = config.get("plugins").map_or(&[][..], one_or_more).iter();
    plugins
        .filter_map(Value::as_str)
        .map(Input::package)
        .collect()
}

pub fn unocss_defaults(project: &Project) -> Vec<Input> {
    let sheet = Input::new(Kind::Ignore("ignoreDependencies"), "uno.css");
    icon_sets(project).chain([sheet]).collect()
}

pub fn icons_defaults(project: &Project) -> Vec<Input> {
    let icons = Input::new(Kind::Ignore("ignoreUnresolved"), "~icons/.*");
    icon_sets(project).chain([icons]).collect()
}

/// Only the names of classes and virtual modules show which ones are in use.
fn icon_sets<'p>(project: &'p Project) -> impl Iterator<Item = Input> + 'p {
    let kinds = ["dependencies", "devDependencies"].into_iter();
    let names = kinds.flat_map(|kind| project.listed(kind));
    let names = names.filter(|name| name == "@iconify/json" || name.starts_with("@iconify-json/"));
    names.map(Input::package)
}
