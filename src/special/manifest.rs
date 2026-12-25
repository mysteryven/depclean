//! Tools that are configured in `package.json` only.

use serde_json::Value;

use super::File;
use crate::package::package_name;

pub fn commitizen(file: &File) -> Vec<String> {
    let path = || {
        let config = file.manifest.filter(|_| file.is_root_manifest())?;
        let path = config.pointer("/config/commitizen/path")?.as_str()?;
        if path.starts_with('.') {
            // Other paths belong to the project.
            let path = path
                .trim_start_matches("./")
                .strip_prefix("node_modules/")?;
            return package_name(path);
        }
        package_name(path)
    };
    path().into_iter().collect()
}

pub fn feross_standard(file: &File) -> Vec<String> {
    if !file.is_root_manifest() || !file.has_dep("standard") {
        return Vec::new();
    }
    let parser = file
        .manifest
        .and_then(|manifest| manifest.pointer("/standard/parser"));
    package_in(parser)
}

pub fn husky(file: &File) -> Vec<String> {
    package_if_configured(file, "husky")
}

pub fn lint_staged(file: &File) -> Vec<String> {
    package_if_configured(file, "lint-staged")
}

pub fn prettier(file: &File) -> Vec<String> {
    package_in(file.manifest.and_then(|manifest| manifest.get("prettier")))
}

/// Since React 17, JSX doesn't need an import.
pub fn react17(file: &File) -> Vec<String> {
    let version = || {
        let version = file.manifest?.pointer("/dependencies/react")?.as_str()?;
        let start = version.find(|c: char| c.is_ascii_digit())?;
        let digits = version[start..].split(|c: char| !c.is_ascii_digit());
        digits.into_iter().next()?.parse::<u32>().ok()
    };
    match version() {
        Some(17..) => vec!["react".to_string()],
        _ => Vec::new(),
    }
}

fn package_if_configured(file: &File, name: &str) -> Vec<String> {
    let config = file.manifest.and_then(|manifest| manifest.get(name));
    match config {
        None | Some(Value::Null | Value::Bool(false)) => Vec::new(),
        Some(_) => vec![name.to_string()],
    }
}

fn package_in(value: Option<&Value>) -> Vec<String> {
    let name = value.and_then(Value::as_str).and_then(package_name);
    name.into_iter().collect()
}
