//! Ember, its addons, and the modules that those provide.

use std::{collections::BTreeSet, fs, path::Path};

use serde_json::Value;

use super::{file, find_installed, lists, text, ConfigFile, Input, Kind, Project};
use crate::{
    package::{keys, package_name, read_json},
    project::{path::join, tsconfig::SourceMap},
    value::strings,
};

const FILES: &str = "**/*.{js,ts,gjs,gts}";

fn alias(name: impl Into<String>, target: impl Into<String>) -> Input {
    Input::new(Kind::Alias(vec![target.into()]), name)
}

pub fn is_used(project: &Project) -> bool {
    lists(project.manifest, "ember-source")
}

fn is_addon(manifest: &Value) -> bool {
    strings(manifest.get("keywords")).contains(&"ember-addon")
}

/// Reads `ember-addon` in `package.json`.
/// See https://cli.emberjs.com/release/writing-addons/in-repo-addons/.
pub fn read(config: &Value, config_file: &ConfigFile) -> Vec<Input> {
    let main = text(config, "main").map(|path| file(path).production());
    let mut inputs: Vec<Input> = main.into_iter().collect();
    for path in strings(config.get("paths")) {
        inputs.push(Input::entry(join(path, "index.js")));
        for dir in ["addon", "app"] {
            inputs.push(Input::entry(join(path, &format!("{dir}/{FILES}"))).production());
        }
        let dir = join(config_file.dir(), path);
        let manifest = read_json(&Path::new(&dir).join("package.json")).unwrap_or_default();
        if let Some(name) = text(&manifest, "name") {
            inputs.push(alias(name, join(&dir, "addon")));
            inputs.push(alias(format!("{name}/*"), join(&dir, "addon/*")));
        }
    }
    inputs
}

/// See https://cli.emberjs.com/release/basic-use/folder-layout/.
pub fn defaults(project: &Project) -> Vec<Input> {
    let manifest = project.manifest;
    let mut inputs = Vec::new();
    // Code imports files of the app by its name.
    let name = text(manifest, "name").filter(|_| manifest.get("exports").is_none());
    if is_addon(manifest) && manifest.get("exports").is_none() {
        inputs.push(alias("dummy/tests/*", "./tests/*"));
        inputs.push(alias("dummy/*", "./tests/dummy/app/*"));
        // Its other files, such as `config/environment`, are for the build.
        inputs.push(Input::new(Kind::Ignore("ignoreDependencies"), "dummy"));
        inputs.push(Input::entry(format!("app/{FILES}")).production());
    } else if let Some(name) = name {
        inputs.push(alias(format!("{name}/tests/*"), "./tests/*"));
        inputs.push(alias(format!("{name}/*"), "./app/*"));
    }
    if lists(manifest, "ember-auto-import") {
        inputs.push(Input::package("webpack").production().optional(true));
    }

    // Embroider makes it.
    let mut provided = BTreeSet::from(["@embroider/virtual".to_string()]);
    if lists(manifest, "ember-fetch") {
        provided.insert("fetch".to_string());
    }
    for kind in ["dependencies", "devDependencies", "peerDependencies"] {
        for name in keys(manifest, kind) {
            let (is_loaded, modules) = match project.installed(&name) {
                Some((dir, addon)) => (is_loaded(&addon), find_provided(&name, &dir, &addon)),
                // Only the name can tell.
                None => (name.contains("ember"), Vec::new()),
            };
            provided.extend(modules);
            if is_loaded && kind != "peerDependencies" {
                inputs.push(Input {
                    is_production: kind == "dependencies",
                    ..Input::package(name)
                });
            }
        }
    }
    provided.retain(|name| !lists(manifest, name));
    let provided = provided.into_iter();
    inputs.extend(provided.map(|name| Input::new(Kind::Ignore("ignoreDependencies"), name)));
    inputs
}

/// Whether Ember loads an addon by itself. One in the newer format has to be
/// imported, unless it adds something to the app.
fn is_loaded(manifest: &Value) -> bool {
    let settings = manifest.get("ember-addon").unwrap_or(&Value::Null);
    let is_new = settings.get("version").and_then(Value::as_u64) == Some(2);
    let mut additions = [
        "app-js",
        "public-assets",
        "implicit-modules",
        "implicit-scripts",
        "implicit-styles",
        "renamed-modules",
    ]
    .iter();
    let is_filled = |key: &str| match settings.get(key) {
        Some(Value::Array(items)) => !items.is_empty(),
        Some(Value::Object(items)) => !items.is_empty(),
        _ => false,
    };
    is_addon(manifest) && (!is_new || additions.any(|key| is_filled(key)))
}

/// The packages that code can import because of an addon.
fn find_provided(name: &str, dir: &Path, manifest: &Value) -> Vec<String> {
    if !is_addon(manifest) {
        return Vec::new();
    }
    // Addons that it brings along.
    let mut found = keys(manifest, "dependencies");
    found.retain(|name| {
        let installed = find_installed(dir, name);
        installed.is_some_and(|(_, manifest)| is_addon(&manifest))
    });
    match manifest.pointer("/ember-addon/renamed-modules") {
        Some(modules) => {
            let modules = modules.as_object().into_iter().flatten();
            found.extend(modules.filter_map(|(specifier, _)| package_name(specifier)));
        }
        None if name == "ember-source" => {
            found.extend(module_names(&dir.join("dist/packages")));
            found.extend(module_names(&dir.join("dist/dependencies")));
        }
        None => {}
    }
    found
}

/// The packages in a directory, such as `rsvp.js` and `@ember/debug`.
fn module_names(dir: &Path) -> Vec<String> {
    let names = |dir: &Path| -> Vec<String> {
        let entries = fs::read_dir(dir).into_iter().flatten().flatten();
        let names = entries.map(|entry| entry.file_name().to_string_lossy().into_owned());
        let names = names.map(|name| name.strip_suffix(".js").unwrap_or(&name).to_string());
        names.collect()
    };
    let mut found = Vec::new();
    for name in names(dir) {
        match name.starts_with('@') {
            true => {
                let scoped = names(&dir.join(&name)).into_iter();
                found.extend(scoped.map(|module| format!("{name}/{module}")));
            }
            false => found.push(name),
        }
    }
    found
}

/// Embroider builds the files of an addon in the newer format from `src`.
pub fn source_map(project: &Project) -> Option<SourceMap> {
    lists(project.manifest, "@embroider/addon-dev").then(|| SourceMap {
        src_dir: join(project.dir, "src"),
        out_dir: join(project.dir, "dist"),
    })
}
