use std::fs;

use serde_json::Value;

use super::File;
use crate::{
    package::package_name,
    value::{parse_config, strings},
};

const REPORTERS: &[&str] = &[
    "dot",
    "doc",
    "tap",
    "json",
    "html",
    "list",
    "min",
    "spec",
    "nyan",
    "xunit",
    "markdown",
    "progress",
    "landing",
    "json-stream",
];
const TYPES: &str = "@types/mocha";

pub fn parse(file: &File) -> Vec<String> {
    let mut command = None;
    let mut config = None;
    if file.path == file.root.join("test/mocha.opts") {
        command = Some(file.source);
    } else if matches!(
        file.name,
        ".mocharc.json" | ".mocharc.jsonc" | ".mocharc.js" | ".mocharc.yml" | ".mocharc.yaml"
    ) {
        config = parse_config(file.path, file.source);
    } else {
        command = file
            .scripts
            .iter()
            .find_map(|script| script.find("mocha").map(|start| &script[start..]));
        config = file
            .manifest
            .and_then(|manifest| manifest.get("mocha"))
            .cloned();
    }
    if command.is_none() && config.is_none() {
        return Vec::new();
    }

    let mut found = Vec::new();
    if let Some(command) = command {
        if let Some((_, options)) = read_option_file(file, command, "--opts") {
            add_command(&options, &mut found);
        }
        if let Some((path, source)) = read_option_file(file, command, "--config") {
            if let Some(config) = parse_config(&path, &source) {
                add_config(&config, &mut found);
            }
        }
        add_command(command, &mut found);
    }
    if let Some(config) = &config {
        add_config(config, &mut found);
    }

    let mut found: Vec<String> = found.iter().filter_map(|name| package_name(name)).collect();
    found.push(TYPES.to_string());
    found.retain(|name| file.has_dep(name));
    found
}

/// Reads the file given by `option`.
fn read_option_file(
    file: &File,
    command: &str,
    option: &str,
) -> Option<(std::path::PathBuf, String)> {
    let mut words = command.split_whitespace();
    words.find(|word| *word == option)?;
    let path = file.path.parent()?.join(words.next()?);
    let source = fs::read_to_string(&path).ok()?;
    Some((path, source))
}

fn add_command(command: &str, found: &mut Vec<String>) {
    let words: Vec<&str> = command.split_whitespace().collect();
    for pair in words.windows(2) {
        let is_used = match pair[0] {
            "--require" => true,
            "--reporter" => !REPORTERS.contains(&pair[1]),
            _ => false,
        };
        if is_used && !pair[1].starts_with("--") {
            found.push(pair[1].to_string());
        }
    }
}

fn add_config(config: &Value, found: &mut Vec<String>) {
    let reporters = strings(config.get("reporter"))
        .into_iter()
        .filter(|reporter| !REPORTERS.contains(reporter));
    let requires = strings(config.get("require")).into_iter();
    found.extend(requires.chain(reporters).map(String::from));
}
