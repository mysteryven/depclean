//! Finds settings that make no difference.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use serde_json::{json, Value};

use super::{
    config::{Config, IgnoredFiles, Workspace, EXTENSIONS},
    files::Report,
    gitignore::GitIgnore,
    glob::{escape, is_glob, Glob, Globs},
    ignores::Ignores,
    issues::{Ignored, Settings},
    path::{extension, is_declaration, join, relative, to_text},
};
use crate::package::keys;

/// Paths are relative to the root.
pub type Hint = Value;

/// A hint about a setting of a workspace.
pub fn in_workspace(
    kind: &str,
    identifier: Value,
    workspace: &str,
    config_key: Option<&str>,
) -> Hint {
    let mut hint = json!({ "type": kind, "identifier": identifier, "workspaceName": workspace });
    if let Some(key) = config_key {
        hint["configKey"] = key.into();
    }
    hint
}

/// What the types of hints say, in the order of the report.
const MESSAGES: &[(&str, &str)] = &[
    (
        "entry-top-level",
        "Remove unused {}, or move to \"workspaces\"",
    ),
    (
        "project-top-level",
        "Remove unused {}, or move to \"workspaces\"",
    ),
    ("workspaces", "Remove from {}"),
    ("ignore", "Remove from {}"),
    ("ignoreFiles", "Remove from {}"),
    ("ignoreWorkspaces", "Remove from {}"),
    ("ignoreDependencies", "Remove from {}"),
    ("ignoreBinaries", "Remove from {}"),
    ("ignoreUnresolved", "Remove from {}"),
    ("cycles.allow", "Remove from {}"),
    ("entry-empty", "Refine {} pattern (no matches)"),
    ("project-empty", "Refine {} pattern (no matches)"),
    ("entry-redundant", "Remove redundant pattern from {}"),
    ("project-redundant", "Remove redundant pattern from {}"),
    (
        "project-extension-unregistered",
        "Extension in {} not registered as a compiler",
    ),
    (
        "project-extension-excluded",
        "Compiled extension excluded by {} (imports not followed)",
    ),
    ("package-entry", "Package entry file not found in {}"),
];

/// How many hints of a type to show.
const MAX_HINTS: usize = 10;

/// What to change in the configuration, which is at `place`.
pub fn describe(report: &Report, settings: &Settings, place: &str) -> Option<String> {
    let get = |hint: &'_ Hint, key: &str| -> Option<String> {
        Some(hint.get(key)?.as_str()?.to_string())
    };
    // The others can be about something that wasn't looked for.
    let is_known = |kind: &str| match kind {
        "ignoreDependencies" => true,
        "cycles.allow" => settings.has("cycles"),
        _ => settings.has("files"),
    };
    let mut lines = Vec::new();
    let mut count = 0;
    for (kind, message) in MESSAGES.iter().filter(|(kind, _)| is_known(kind)) {
        let hints = report.config_hints.iter();
        let hints = hints.filter(|hint| hint["type"] == *kind);
        let hints: Vec<&Hint> = hints.collect();
        count += hints.len();
        for hint in hints.iter().take(MAX_HINTS) {
            let pattern = hint["identifier"].get("$regex").and_then(Value::as_str);
            let name = match pattern {
                Some(pattern) => pattern.replace("\\/", "/"),
                None => match hint["identifier"].as_str() {
                    Some(".") => ". (root)".to_string(),
                    name => name.unwrap_or_default().to_string(),
                },
            };
            let mut path = vec![place.to_string()];
            let workspace = get(hint, "configKey");
            let workspace =
                workspace.or_else(|| get(hint, "workspaceName").filter(|name| name != "."));
            path.extend(workspace.map(|name| match name.as_str() {
                "." => "(root)".to_string(),
                _ => name,
            }));
            path.push(kind.split('-').next().unwrap_or(kind).to_string());
            let path = match *kind {
                "package-entry" => get(hint, "filePath").unwrap_or_default(),
                _ => path.join(" → "),
            };
            let reason = match hint["reason"].as_str() {
                Some("no-issues") if *kind == "ignoreFiles" => " (files are used)",
                Some("no-issues") => " (no issues)",
                Some("gitignored") => " (gitignored)",
                Some("no-matches") => " (no matches)",
                _ => "",
            };
            lines.push((name, message.replace("{}", &path) + reason));
        }
        if hints.len() > MAX_HINTS {
            let more = hints.len() - MAX_HINTS;
            lines.push((format!("...{more} more similar hints"), String::new()));
        }
    }
    let width = lines.iter().map(|(name, _)| name.chars().count()).max()?;
    let lines = lines.iter().map(|(name, message)| {
        let line = format!("{name:width$}  {message}");
        line.trim_end().to_string()
    });
    let lines: Vec<String> = lines.collect();
    Some(format!(
        "Configuration hints ({count})\n{}",
        lines.join("\n")
    ))
}

/// Tags in comments of exports that make no difference.
pub fn describe_tags(report: &Report) -> Option<String> {
    let hints = report.tag_hints.iter().map(|hint| {
        let get = |key: &str| hint[key].as_str().unwrap_or_default();
        let (file, name, tag) = (get("filePath"), get("identifier"), get("tagName"));
        format!("\nUnused tag in {file}: {name} → {tag}")
    });
    let hints: Vec<String> = hints.collect();
    (!hints.is_empty()).then(|| format!("Tag hints ({}){}", hints.len(), hints.concat()))
}

/// The root first, and then packages before those that they depend on.
fn order(workspaces: &[Workspace]) -> Vec<&Workspace> {
    let depth = |workspace: &&Workspace| {
        let name = &workspace.name;
        (name.split('/').count(), name.len())
    };
    let (root, mut rest): (Vec<_>, Vec<_>) = workspaces.iter().partition(|other| other.name == ".");
    // Names of the same depth and length end up in alphabetical order.
    rest.reverse();
    rest.sort_by_key(depth);
    let names: HashSet<&str> = rest.iter().filter_map(|other| name_of(other)).collect();
    let needs = |workspace: &Workspace| -> Vec<String> {
        let kinds = [
            "peerDependencies",
            "devDependencies",
            "optionalDependencies",
            "dependencies",
        ];
        let all = kinds
            .iter()
            .flat_map(|kind| keys(&workspace.manifest, kind));
        let own = name_of(workspace);
        all.filter(|name| names.contains(name.as_str()) && own != Some(name))
            .collect()
    };
    let mut waiting: Vec<_> = rest
        .into_iter()
        .map(|other| (other, needs(other)))
        .collect();
    let mut sorted: Vec<&Workspace> = Vec::new();
    while !waiting.is_empty() {
        let is_ready = |(_, needs): &(&Workspace, Vec<String>)| needs.is_empty();
        let (mut ready, others): (Vec<_>, Vec<_>) = waiting.into_iter().partition(is_ready);
        waiting = others;
        // They need each other.
        if ready.is_empty() {
            ready = std::mem::take(&mut waiting);
        }
        for (_, needs) in &mut waiting {
            needs.retain(|name| !ready.iter().any(|(other, _)| name_of(other) == Some(name)));
        }
        sorted.extend(ready.into_iter().map(|(workspace, _)| workspace));
    }
    root.into_iter().chain(sorted.into_iter().rev()).collect()
}

fn name_of(workspace: &Workspace) -> Option<&str> {
    workspace.manifest.get("name")?.as_str()
}

/// What a workspace has entries for without a configuration.
pub struct Published {
    /// Patterns for what `package.json` publishes.
    pub entries: Globs,
    pub declarations: Globs,
    /// What `package.json` names that doesn't exist.
    pub missing: Vec<String>,
}

pub struct Project<'p> {
    pub root: &'p str,
    pub config: &'p Config,
    pub workspaces: &'p [Workspace],
    /// All packages, also those to ignore.
    pub names: &'p [String],
    pub settings: &'p Settings,
    pub files: &'p [String],
    /// Modules that are in use, and other files of the project.
    pub seen: &'p [String],
    /// For each workspace.
    pub published: &'p [Published],
    /// The files that scripts run.
    pub started: &'p HashSet<String>,
}

impl Project<'_> {
    pub fn find_hints(&self, files: &Ignored, names: &Ignores, cycles: Vec<Hint>) -> Vec<Hint> {
        let mut hints = Vec::new();
        let mut order = order(self.workspaces);
        order.retain(|workspace| workspace.is_included);
        for (at, workspace) in order.iter().enumerate() {
            let missing = &self.published_by(workspace).missing;
            let file = join(&workspace.name, "package.json");
            hints.extend(missing.iter().map(|target| {
                let mut hint = in_workspace(
                    "package-entry",
                    target.as_str().into(),
                    &workspace.name,
                    None,
                );
                hint["filePath"] = file.as_str().into();
                hint
            }));
            if !self.config.mode.is_production() {
                hints.extend(self.check_patterns("entry", &order[..=at]));
                hints.extend(self.check_patterns("project", &order[..=at]));
            }
        }
        hints.extend(cycles);
        let kinds = ["dependencies", "unlisted", "unresolved", "binaries"];
        if kinds.iter().any(|kind| self.settings.has(kind)) {
            hints.extend(names.hints(&order, self.workspaces));
        }
        hints.extend(self.check_workspaces());
        if self.settings.has("files") && !self.config.mode.is_production() {
            hints.extend(self.check_ignored("ignore", &order, files));
            hints.extend(self.check_ignored("ignoreFiles", &order, files));
        }
        hints.extend(self.check_top_level());
        settle(hints, self.workspaces)
    }

    fn published_by(&self, workspace: &Workspace) -> &Published {
        let mut workspaces = self.workspaces.iter().zip(self.published);
        let found = workspaces.find(|(other, _)| other.name == workspace.name);
        found.expect("every workspace has one").1
    }

    /// Finds patterns of the last workspace that match nothing, or only what is known
    /// without them. The workspaces before it can know files too.
    fn check_patterns(&self, kind: &str, workspaces: &[&Workspace]) -> Vec<Hint> {
        let Some((workspace, before)) = workspaces.split_last() else {
            return Vec::new();
        };
        let mode = self.config.mode;
        let (all, globs) = match kind {
            "entry" => (&workspace.entry, workspace.entry_globs(mode)),
            _ => (&workspace.project, workspace.project_globs(mode, &[], &[])),
        };
        let patterns = all.iter().map(String::as_str);
        let patterns: Vec<&str> = patterns.filter(|text| !text.starts_with('!')).collect();
        let own = patterns.iter().filter(|text| !is_default(kind, text));
        let own: Vec<&str> = own.copied().collect();
        if own.is_empty() {
            return Vec::new();
        }
        let hint = |problem: &str, identifier: &str| {
            let key = workspace.config_key.as_deref();
            let kind = format!("{kind}-{problem}");
            in_workspace(&kind, identifier.into(), &workspace.name, key)
        };
        let files = globs.find(self.files);
        let is_missing = |pattern: &str| {
            let pattern = join(&escape(&workspace.name), without_mark(pattern));
            let glob = Glob::new(&pattern);
            !files.iter().any(|file| glob.matches(file))
                && !(kind == "entry" && has_hidden_file(self.root, &glob, &globs))
        };
        if files.is_empty() && patterns.iter().all(|pattern| is_missing(pattern)) {
            let unused = own.iter().map(|text| hint("empty", without_mark(text)));
            return unused.collect();
        }

        let is_known = |file: &str| {
            let path = join(self.root, file);
            let is_entry = |workspace: &Workspace| workspace.entry_globs(mode).matches(file);
            let is_published = |workspace: &Workspace| {
                let Published {
                    entries,
                    declarations,
                    ..
                } = self.published_by(workspace);
                entries.matches(file) || is_declaration(file) && declarations.matches(file)
            };
            let is_project =
                |workspace: &Workspace| workspace.project_globs(mode, &[], &[]).matches(file);
            // Their exports aren't checked, so an entry for them makes a difference.
            let is_tool = self.started.contains(&path) || self.config.file.as_ref() == Some(&path);
            let is_included = kind == "entry" && self.settings.includes_entries_of(workspace);
            is_tool && !is_included
                || EXTENSIONS.contains(&extension(file))
                    && self.files.iter().any(|other| other == file)
                    && (workspaces.iter().any(|other| is_published(other))
                        || before.iter().any(|other| is_entry(other))
                        || kind == "project"
                            && (is_entry(workspace)
                                || before.iter().any(|other| is_project(other))))
        };
        let mut hints = Vec::new();
        for pattern in &patterns {
            let file = join(&workspace.name, without_mark(pattern));
            let is_repeated =
                !pattern.ends_with('!') && patterns.contains(&format!("{pattern}!").as_str());
            if is_repeated || !is_glob(pattern) && is_known(&file) {
                hints.push(hint("redundant", pattern));
            } else if is_missing(pattern) {
                hints.push(hint("empty", pattern));
            }
        }
        if kind == "project" {
            let [unregistered, excluded] = self.check_extensions(workspace, &own);
            let unregistered = unregistered.iter();
            hints.extend(unregistered.map(|name| hint("extension-unregistered", name)));
            hints.extend(excluded.iter().map(|name| hint("extension-excluded", name)));
        }
        hints
    }

    /// Extensions in the patterns that can't be read, and those that can but aren't in
    /// the patterns.
    fn check_extensions(&self, workspace: &Workspace, patterns: &[&str]) -> [Vec<String>; 2] {
        let given = self.config.get("compilers").and_then(Value::as_object);
        let given = given
            .into_iter()
            .flatten()
            .filter(|(_, value)| **value != false);
        let given = given.map(|(name, _)| format!(".{}", name.trim_start_matches('.')));
        let known: Vec<String> = given
            .chain(workspace.compilers.own_extensions().map(String::from))
            .collect();

        let mut listed: Vec<String> = Vec::new();
        for name in patterns.iter().flat_map(|pattern| extensions_of(pattern)) {
            if !listed.contains(&name) {
                listed.push(name);
            }
        }
        let excluded = known.iter().cloned();
        let excluded = excluded.filter(|name| !listed.is_empty() && !listed.contains(name));
        let excluded = excluded.collect();
        listed.retain(|name| !EXTENSIONS.contains(&name.as_str()) && !known.contains(name));
        [listed, excluded]
    }

    /// Finds workspaces in the configuration that don't exist.
    fn check_workspaces(&self) -> Vec<Hint> {
        let has = |pattern: &str| {
            let glob = Glob::new(pattern);
            self.names.iter().any(|name| glob.matches(name))
        };
        let mut hints = Vec::new();
        for key in self.config.workspace_keys() {
            let is_found = match key.contains('*') {
                true => has(key),
                false => self.names.contains(key),
            };
            if !is_found {
                hints.push(json!({ "type": "workspaces", "identifier": key }));
            }
        }
        for pattern in &self.config.list("ignoreWorkspaces") {
            let pattern = without_mark(pattern);
            let is_found = match pattern.strip_prefix('!') {
                Some(other) => {
                    let glob = Glob::new(other);
                    self.names.iter().any(|name| !glob.matches(name))
                }
                None => has(pattern),
            };
            let dir = join(self.root, pattern);
            let dir = Path::new(&dir);
            let is_other_dir = dir.is_dir() && !dir.join("package.json").is_file();
            if !is_found && !is_other_dir {
                hints.push(json!({ "type": "ignoreWorkspaces", "identifier": pattern }));
            }
        }
        hints
    }

    /// Finds patterns that leave out no issue, and why.
    fn check_ignored(&self, key: &str, order: &[&Workspace], left_out: &Ignored) -> Vec<Hint> {
        let mut found: Vec<(String, Vec<IgnoredFiles>)> = Vec::new();
        let ignored = self.config.ignored(order.iter().copied(), key).into_iter();
        for ignored in ignored.filter(|ignored| !ignored.pattern.starts_with('!')) {
            let mut known = found.iter_mut();
            match known.find(|(pattern, _)| *pattern == ignored.pattern) {
                None => found.push((ignored.pattern.clone(), vec![ignored])),
                Some((_, same)) => {
                    let is_root = ignored.workspace.as_deref().is_none_or(|name| name == ".");
                    let mut others = same.iter();
                    if !is_root && !others.any(|other| other.workspace == ignored.workspace) {
                        same.push(ignored);
                    }
                }
            }
        }
        let git = GitIgnore::default();
        let mut hints = Vec::new();
        for (pattern, same) in found {
            let glob = Glob::new(&pattern);
            if left_out.is_needed(key, &glob) {
                continue;
            }
            let has_file = self.seen.iter().any(|file| glob.matches(file));
            for ignored in same {
                let given = Glob::new(&ignored.given);
                let dir = join(self.root, ignored.workspace.as_deref().unwrap_or("."));
                let is_hidden =
                    || !given.base().is_empty() && git.is_ignored(&join(&dir, given.base()));
                let reason = match has_file {
                    true => "no-issues",
                    false if is_hidden() => "gitignored",
                    false => "no-matches",
                };
                // It is there without a value for those at the top.
                let mut hint = json!({
                    "type": key,
                    "identifier": ignored.given,
                    "workspaceName": ignored.workspace,
                    "reason": reason,
                });
                if let Some(key) = ignored.config_key {
                    hint["configKey"] = key.into();
                }
                hints.push(hint);
            }
        }
        hints
    }

    /// With several packages, these patterns at the top apply to none of them.
    fn check_top_level(&self) -> Vec<Hint> {
        if self.names.len() < 2 {
            return Vec::new();
        }
        let hints = ["entry", "project"].iter().filter_map(|kind| {
            let patterns = self.config.list(kind);
            let first = patterns.first()?;
            let more = if patterns.len() > 1 { ", …" } else { "" };
            let identifier = format!("[{first}{more}]");
            Some(json!({ "type": format!("{kind}-top-level"), "identifier": identifier }))
        });
        hints.collect()
    }
}

/// Whether the pattern is there without a configuration.
fn is_default(kind: &str, pattern: &str) -> bool {
    let extensions: Vec<&str> = EXTENSIONS.iter().map(|name| &name[1..]).collect();
    let end = format!("{{{}", extensions.join(","));
    match kind {
        "project" => pattern.starts_with(&format!("**/*.{end}")),
        _ => ["", "src/"]
            .iter()
            .any(|dir| pattern.starts_with(&format!("{dir}{{index,cli,main}}.{end}"))),
    }
}

fn without_mark(pattern: &str) -> &str {
    pattern.strip_suffix('!').unwrap_or(pattern)
}

/// Patterns for entry files also find what Git ignores.
fn has_hidden_file(root: &str, glob: &Glob, all: &Globs) -> bool {
    let mut walk = ignore::WalkBuilder::new(join(root, glob.base()));
    let walk = walk.standard_filters(false).filter_entry(|entry| {
        let name = entry.file_name();
        name != "node_modules" && name != ".git"
    });
    let files = walk.build().flatten();
    let mut files = files.filter(|entry| entry.file_type().is_some_and(|kind| kind.is_file()));
    files.any(|entry| {
        let path = to_text(entry.path());
        relative(root, &path).is_some_and(|file| glob.matches(file) && all.matches(file))
    })
}

/// The extensions that the last part of a pattern names, such as `*.{a,b}`.
fn extensions_of(pattern: &str) -> Vec<String> {
    let pattern = pattern.strip_suffix('!').unwrap_or(pattern);
    let name = pattern.rsplit('/').next().unwrap_or(pattern);
    let is_word =
        |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_alphanumeric());
    let group = |close: char, open: char| {
        let (start, names) = name.strip_suffix(close)?.rsplit_once(open)?;
        let is_plain = !names.contains(['{', '}', '(', ')']);
        is_plain.then_some((start, names))
    };
    let (start, names, separator) = if let Some((start, names)) = group('}', '{') {
        (start, names, ',')
    } else if let Some((start, names)) = group(')', '(') {
        (start.trim_end_matches(['@', '+', '*', '?']), names, '|')
    } else {
        let name = name.rsplit_once('.').map(|(_, name)| name);
        let name = name.filter(|name| is_word(name));
        return name.map(|name| format!(".{name}")).into_iter().collect();
    };
    if !start.ends_with('.') {
        return Vec::new();
    }
    let names = names.split(separator).map(str::trim);
    let names = names.filter(|name| is_word(name));
    names.map(|name| format!(".{name}")).collect()
}

/// Merges what is the same for all workspaces that a key such as `packages/*` is for,
/// and leaves out what isn't the same for all of them.
fn settle(hints: Vec<Hint>, workspaces: &[Workspace]) -> Vec<Hint> {
    let text = |hint: &Hint, key: &str| hint.get(key).map(Value::to_string);
    // The last one of the same hints stays, at the place of the first.
    let mut unique: Vec<Hint> = Vec::new();
    let mut places = HashMap::new();
    for hint in hints {
        let key = ["workspaceName", "type", "identifier"].map(|key| text(&hint, key));
        let place = *places.entry(key).or_insert(unique.len());
        match unique.get_mut(place) {
            Some(known) => *known = hint,
            None => unique.push(hint),
        }
    }

    let mut groups: Vec<(Hint, HashSet<String>)> = Vec::new();
    let mut places = HashMap::new();
    for hint in unique {
        let place = text(&hint, "configKey").or_else(|| text(&hint, "workspaceName"));
        let key = (place, text(&hint, "type"), text(&hint, "identifier"));
        let workspace = hint.get("workspaceName").and_then(Value::as_str);
        let workspace = workspace.map(String::from);
        let place = *places.entry(key).or_insert(groups.len());
        match groups.get_mut(place) {
            Some((_, found)) => found.extend(workspace),
            None => groups.push((hint, workspace.into_iter().collect())),
        }
    }
    groups.retain(|(hint, found)| {
        let kind = hint["type"].as_str().unwrap_or_default();
        let key = hint.get("configKey").and_then(Value::as_str);
        let Some(key) = key.filter(|key| *key != "." && !kind.starts_with("project-extension"))
        else {
            return true;
        };
        let workspaces = workspaces.iter();
        let same = workspaces.filter(|workspace| workspace.config_key.as_deref() == Some(key));
        found.len() >= same.count()
    });
    groups.into_iter().map(|(hint, _)| hint).collect()
}
