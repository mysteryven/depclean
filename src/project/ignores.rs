//! Packages, programs and specifiers to leave out by name, and which of those
//! settings nothing needs.

use std::cell::Cell;

use regex::Regex;
use serde_json::{json, Value};

use super::{
    config::{Config, Workspace},
    hints::{self, Hint},
    issues::{is_pattern, to_pattern, Ignored, Settings},
    resolve::package_of,
};
use crate::value::REGEX;

const KEYS: [&str; 3] = ["ignoreDependencies", "ignoreBinaries", "ignoreUnresolved"];

struct Item {
    name: Value,
    pattern: Regex,
    /// The key of the configuration of the workspace that has it.
    config_key: Option<String>,
    is_used: Cell<bool>,
}

/// The names for each of the keys.
type Lists = [Vec<Item>; 3];

pub struct Ignores<'c> {
    settings: &'c Settings,
    files: &'c Ignored,
    workspaces: Vec<Lists>,
    /// The index of the root, whose names are for all workspaces.
    root: usize,
}

impl<'c> Ignores<'c> {
    pub fn new(
        config: &Config,
        workspaces: &[Workspace],
        settings: &'c Settings,
        files: &'c Ignored,
    ) -> Self {
        let read = |name: &str| KEYS.map(|key| read_items(config, name, key));
        let mut lists: Vec<Lists> = workspaces.iter().map(|other| read(&other.name)).collect();
        let root = workspaces
            .iter()
            .position(|workspace| workspace.name == ".");
        Self {
            settings,
            files,
            root: root.unwrap_or_else(|| {
                lists.push(read("."));
                lists.len() - 1
            }),
            workspaces: lists,
        }
    }

    /// Adds a name that a tool brings along, which no hint is about.
    pub fn add(&mut self, setting: &str, workspace: usize, name: &str) {
        let key = KEYS.iter().position(|key| *key == setting);
        let item = key.zip(to_pattern(&name.into())).map(|(key, pattern)| {
            let item = Item {
                name: name.into(),
                pattern,
                config_key: None,
                is_used: Cell::new(true),
            };
            (key, item)
        });
        if let Some((key, item)) = item {
            self.workspaces[workspace][key].push(item);
        }
    }

    /// Whether to drop an issue that is about `name`. This can make use of a setting,
    /// unless the issue isn't reported anyway.
    pub fn has(&self, kind: &str, file: &str, workspace: usize, name: &str) -> bool {
        if !self.settings.has(kind) || self.files.has(kind, file) {
            return true;
        }
        let [packages, programs, unresolved] = [0, 1, 2];
        if kind == "binaries" {
            return self.uses(programs, workspace, name);
        }
        let is_ignored = package_of(name).is_some_and(|package| {
            // They always come with a project.
            matches!(package, "knip" | "typescript") || self.uses(packages, workspace, package)
        });
        is_ignored || kind == "unresolved" && self.uses(unresolved, workspace, name)
    }

    fn uses(&self, key: usize, workspace: usize, name: &str) -> bool {
        let lists = [workspace, self.root].into_iter();
        let mut items = lists.flat_map(|index| &self.workspaces[index][key]);
        let found = items.find(|item| item.pattern.is_match(name));
        if let Some(item) = found {
            item.is_used.set(true);
        }
        found.is_some()
    }

    /// The names that no issue needs, in the given order of workspaces.
    pub fn hints(&self, order: &[&Workspace], workspaces: &[Workspace]) -> Vec<Hint> {
        let position = |wanted: &Workspace| {
            let mut workspaces = workspaces.iter();
            workspaces.position(|workspace| workspace.name == wanted.name)
        };
        let ordered = order.iter().filter_map(|wanted| position(wanted));
        // The root can be ignored itself, but its names are for all.
        let has_root = order.iter().any(|workspace| workspace.name == ".");
        let without = (!has_root).then_some(self.root);
        let mut hints = Vec::new();
        for index in ordered.chain(without) {
            let workspace = workspaces.get(index).map_or(".", |other| &other.name);
            for (key, items) in KEYS.iter().zip(&self.workspaces[index]) {
                let unused = items.iter().filter(|item| !item.is_used.get());
                hints.extend(unused.map(|item| {
                    let config_key = item.config_key.as_deref();
                    hints::in_workspace(key, item.name.clone(), workspace, config_key)
                }));
            }
        }
        hints
    }
}

fn read_items(config: &Config, workspace: &str, key: &str) -> Vec<Item> {
    let mut items: Vec<Item> = Vec::new();
    let mut seen: Vec<Value> = Vec::new();
    for (name, config_key) in config.ignored_names(workspace, key) {
        // A `!` at the end is only for production, except for specifiers.
        let production = name.as_str().and_then(|name| name.strip_suffix('!'));
        let name = match production.filter(|_| key != "ignoreUnresolved") {
            Some(_) if !config.mode.is_production() => continue,
            Some(name) => name.into(),
            None => name.clone(),
        };
        if seen.contains(&name) {
            continue;
        }
        seen.push(name.clone());
        if let Some(pattern) = to_pattern(&name) {
            items.push(Item {
                name: match name.as_str().filter(|name| is_pattern(name)) {
                    Some(name) => json!({ REGEX: name }),
                    None => name,
                },
                pattern,
                config_key: config_key.map(String::from),
                is_used: Cell::new(false),
            });
        }
    }
    items
}
