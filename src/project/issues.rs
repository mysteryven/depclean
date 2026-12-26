//! Finds unused exports, and decides which issues to report.

use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap, HashSet},
};

use regex::Regex;
use serde_json::{json, Value};

use super::{
    comments::Tags,
    config::{Config, Workspace},
    exports::{Export, Member},
    glob::{Glob, Globs},
    graph::{File, Graph},
    lines::Position,
};
use crate::value::REGEX;

pub struct Issue {
    pub kind: &'static str,
    /// Relative to the root.
    pub file: String,
    pub symbol: String,
    /// The one that has to have the package or the file, if a tool uses it.
    pub workspace: Option<String>,
    /// The export or namespace it is in.
    pub parent: Option<String>,
    pub symbol_kind: &'static str,
    pub position: Position,
    /// All names of the same thing, or the files of a cycle.
    pub symbols: Vec<Symbol>,
}

#[derive(Clone)]
pub struct Symbol {
    pub name: String,
    pub position: Position,
    /// How a file of a cycle imports the next one, and its specifier.
    pub import: Option<(&'static str, String)>,
}

impl Issue {
    pub fn to_details(&self) -> Value {
        let position = |position: &Position| match position.line {
            // It is about the whole file, or nowhere to be found.
            0 => json!({}),
            _ => json!({ "pos": position.offset, "line": position.line, "col": position.column }),
        };
        let mut value = position(&self.position);
        value["symbol"] = json!(self.symbol);
        value["symbolType"] = json!(self.symbol_kind);
        if let Some(workspace) = &self.workspace {
            value["workspace"] = json!(workspace);
        }
        if let Some(parent) = &self.parent {
            value["parentSymbol"] = json!(parent);
        }
        if !self.symbols.is_empty() {
            let symbols = self.symbols.iter().map(|symbol| {
                let mut value = position(&symbol.position);
                value["symbol"] = json!(symbol.name);
                if let Some((kind, specifier)) = &symbol.import {
                    value["kind"] = json!(kind);
                    value["specifier"] = json!(specifier);
                }
                value
            });
            value["symbols"] = symbols.collect();
        }
        value
    }
}

/// Every type of issue with what they are called in the report.
pub const KINDS: [(&str, &str); 18] = [
    ("files", "Unused files"),
    ("subpaths", "Unused subpaths"),
    ("dependencies", "Unused dependencies"),
    ("devDependencies", "Unused devDependencies"),
    (
        "optionalPeerDependencies",
        "Referenced optional peerDependencies",
    ),
    ("unlisted", "Unlisted dependencies"),
    ("binaries", "Unlisted binaries"),
    ("unresolved", "Unresolved imports"),
    ("exports", "Unused exports"),
    ("types", "Unused exported types"),
    ("nsExports", "Exports in used namespace"),
    ("nsTypes", "Exported types in used namespace"),
    ("enumMembers", "Unused exported enum members"),
    ("namespaceMembers", "Unused exported namespace members"),
    ("duplicates", "Duplicate exports"),
    ("catalog", "Unused catalog entries"),
    ("catalogReferences", "Unresolved catalog references"),
    ("cycles", "Circular dependencies"),
];

/// What to report unless told otherwise.
const DEFAULT: [&str; 2] = ["dependencies", "devDependencies"];

/// What `--dependencies` is short for.
pub const DEPENDENCIES: [&str; 6] = [
    "dependencies",
    "unlisted",
    "binaries",
    "unresolved",
    "catalog",
    "catalogReferences",
];

/// What `--exports` is short for.
pub const EXPORTS: [&str; 5] = [
    "exports",
    "types",
    "enumMembers",
    "namespaceMembers",
    "duplicates",
];

/// What the command line and the configuration say about all workspaces.
pub struct Settings {
    pub kinds: HashSet<&'static str>,
    pub includes_entries: bool,
    is_production: bool,
    /// Tags to report only, and tags to leave out.
    pub tags: [Vec<String>; 2],
    /// How severe a type of issue is, unless it's the default.
    rules: HashMap<String, String>,
}

impl Settings {
    pub fn new(
        config: &Config,
        include: &[String],
        exclude: &[String],
        tags: &[String],
        includes_entries: bool,
    ) -> Result<Self, String> {
        let split = |items: &[String]| -> Vec<String> {
            let items = items.iter().flat_map(|item| item.split(','));
            items.map(String::from).collect()
        };
        let (mut include, exclude) = (split(include), split(exclude));
        // Everything but the types that have to be asked for by name.
        let has_all = include.iter().any(|name| name == "all");
        include.retain(|name| name != "all");
        let is_chosen = has_all || !include.is_empty();
        for name in include.iter().chain(&exclude) {
            if !KINDS.iter().any(|(kind, _)| kind == name) {
                return Err(format!("Invalid issue type: {name}"));
            }
        }
        let rules = config.rules();
        let rules_off = rules.iter().filter(|(_, rule)| *rule == "off");
        let mut excluded = config.list("exclude");
        excluded.extend(rules_off.map(|(name, _)| name.clone()));
        excluded.retain(|name| !include.contains(name));
        excluded.extend(exclude.iter().cloned());
        let mut included = config.list("include");
        included.retain(|name| !exclude.contains(name));
        included.extend(include);

        let is_production = config.mode.is_production();
        for list in [&mut included, &mut excluded] {
            if !is_production && list.iter().any(|name| name == "dependencies") {
                list.extend(["devDependencies", "optionalPeerDependencies"].map(String::from));
            }
        }

        if is_production {
            let kinds = [
                "devDependencies",
                "catalog",
                "catalogReferences",
                "subpaths",
            ];
            excluded.extend(kinds.map(String::from));
        }

        let is_add_on = |name: &str| matches!(name, "nsExports" | "nsTypes");
        let is_default = included.iter().all(|name| is_add_on(name)) && (has_all || !is_chosen);
        let kinds = KINDS.iter().map(|(name, _)| *name).filter(|name| {
            let is_included = is_default
                && match has_all {
                    true => !is_add_on(name) && *name != "cycles",
                    false => DEFAULT.contains(name),
                };
            (is_included || included.iter().any(|other| other == name))
                && !excluded.iter().any(|other| other == name)
        });

        let configured = config.list("tags");
        let tags = split(if tags.is_empty() { &configured } else { tags });
        let is_letter = |char: char| char.is_ascii_alphabetic();
        let (without, with): (Vec<_>, Vec<_>) =
            tags.into_iter().partition(|tag| tag.starts_with('-'));
        let clean = |tags: Vec<String>| {
            let tags = tags
                .iter()
                .map(|tag| tag.trim_start_matches(|char| !is_letter(char)));
            let tags = tags.filter(|tag| !tag.is_empty());
            tags.map(|tag| {
                let end = tag.find(|char| !is_letter(char)).unwrap_or(tag.len());
                format!("@{}", &tag[..end])
            })
            .collect()
        };
        Ok(Self {
            kinds: kinds.collect(),
            includes_entries,
            is_production,
            tags: [clean(with), clean(without)],
            rules: rules.into_iter().collect(),
        })
    }

    pub fn severity<'s>(&'s self, kind: &str) -> &'s str {
        match self.rules.get(kind) {
            Some(rule) if rule != "off" => rule,
            _ if kind == "cycles" => "warn",
            _ => "error",
        }
    }

    pub fn has(&self, kind: &str) -> bool {
        self.kinds.contains(kind)
    }

    pub fn needs_packages(&self) -> bool {
        let kinds = [
            "dependencies",
            "devDependencies",
            "optionalPeerDependencies",
            "unlisted",
        ];
        kinds.iter().any(|kind| self.has(kind))
    }

    pub fn needs_exports(&self) -> bool {
        let add_ons = ["nsExports", "nsTypes"];
        EXPORTS.iter().chain(&add_ons).any(|kind| self.has(kind))
    }

    pub fn includes_entries_of(&self, workspace: &Workspace) -> bool {
        let own = workspace.setting("includeEntryExports");
        own.and_then(Value::as_bool)
            .unwrap_or(self.includes_entries)
    }

    /// Whether nothing has to use exports with these tags.
    fn is_exempt(&self, tags: &Tags) -> bool {
        is_public(tags) || self.is_production && tags.contains("@internal")
    }

    fn leaves_out(&self, tag: &String) -> bool {
        self.tags[1].contains(tag)
    }

    pub fn is_ignored(&self, tags: &Tags) -> bool {
        let [with, without] = &self.tags;
        let has = |list: &[String]| list.iter().any(|tag| tags.contains(tag));
        !with.is_empty() && !has(with) || has(without)
    }
}

fn is_public(tags: &Tags) -> bool {
    ["@public", "@beta", "@alias"]
        .iter()
        .any(|tag| tags.contains(*tag))
}

/// Which exports to leave out when their own file uses them.
struct UsedInFile<'c>(Option<&'c Value>);

impl UsedInFile<'_> {
    fn has(&self, kind: &str) -> bool {
        match self.0 {
            Some(Value::Bool(value)) => *value,
            Some(Value::Object(kinds)) => {
                kind != "unknown" && kinds.get(kind).and_then(Value::as_bool).unwrap_or_default()
            }
            _ => false,
        }
    }

    fn is_off(&self) -> bool {
        !matches!(self.0, Some(Value::Bool(true) | Value::Object(_)))
    }
}

struct Finder<'g> {
    graph: &'g Graph,
    settings: &'g Settings,
    file: File,
    includes_entries: bool,
    used_in_file: UsedInFile<'g>,
    ignored_members: Vec<Regex>,
}

pub fn is_pattern(text: &str) -> bool {
    text.contains(['*', '+', '\\', '(', '|', '{', '^', '$'])
}

/// Text that looks like a pattern is one.
pub fn to_pattern(value: &Value) -> Option<Regex> {
    let text = match value {
        Value::String(text) if is_pattern(text) => text,
        Value::String(text) => return Regex::new(&format!("^{}$", regex::escape(text))).ok(),
        value => value.get(REGEX)?.as_str()?,
    };
    Regex::new(text).ok()
}

/// Finds the issues in one file, and tags that make no difference.
pub fn find_in_file(
    graph: &Graph,
    file: File,
    path: &str,
    workspace: &Workspace,
    settings: &Settings,
) -> (Vec<Issue>, Vec<Value>) {
    let ignored = workspace.setting("ignoreMembers").and_then(Value::as_array);
    let ignored = ignored.into_iter().flatten();
    let finder = Finder {
        graph,
        settings,
        file,
        includes_entries: settings.includes_entries_of(workspace),
        used_in_file: UsedInFile(workspace.setting("ignoreExportsUsedInFile")),
        ignored_members: ignored.filter_map(to_pattern).collect(),
    };
    let node = &graph.nodes[file];
    let mut issues = Vec::new();
    let mut tags = Vec::new();
    let mut add = |kind, name: &str, parent: Option<String>, symbol_kind, position| {
        if settings.has(kind) {
            issues.push(Issue {
                workspace: None,
                kind,
                file: path.to_string(),
                symbol: name.to_string(),
                parent,
                symbol_kind,
                position,
                symbols: Vec::new(),
            });
        }
    };
    let needs_exports = [
        "exports",
        "types",
        "nsExports",
        "nsTypes",
        "enumMembers",
        "namespaceMembers",
    ]
    .iter()
    .any(|kind| settings.has(kind));
    if needs_exports && (finder.includes_entries || !node.is_entry) {
        for export in &node.module.exports {
            match finder.check(export) {
                Verdict::Used => {
                    let members = finder.members(export);
                    tags.extend(finder.needless_member_tags(export, &members));
                    for member in members.unused {
                        let kind = match export.kind {
                            "enum" => "enumMembers",
                            _ => "namespaceMembers",
                        };
                        let parent = Some(export.name.clone());
                        add(kind, &member.name, parent, "member", member.position);
                    }
                }
                Verdict::Unused(kind, parent) => {
                    add(kind, &export.name, parent, export.kind, export.position);
                }
                Verdict::Tagged => tags.extend(finder.needless_tags(export)),
                Verdict::Ignored => {}
            }
        }
    }
    if settings.has("duplicates") {
        for symbols in &node.module.duplicates {
            let names: Vec<&str> = symbols.iter().map(|(name, _)| name.as_str()).collect();
            let symbols: Vec<Symbol> = symbols
                .iter()
                .map(|(name, position)| Symbol {
                    name: name.clone(),
                    position: *position,
                    import: None,
                })
                .collect();
            issues.push(Issue {
                workspace: None,
                kind: "duplicates",
                file: path.to_string(),
                symbol: names.join("|"),
                parent: None,
                symbol_kind: "unknown",
                position: symbols[0].position,
                symbols,
            });
        }
    }
    let tags = tags.into_iter().map(|(name, tag)| {
        json!({ "type": "tag", "filePath": path, "identifier": name, "tagName": tag })
    });
    (issues, tags.collect())
}

/// Members of an export to report, and used ones with a tag to leave them out.
#[derive(Default)]
struct Members<'e> {
    unused: Vec<&'e Member>,
    tagged: Vec<&'e Member>,
}

enum Verdict {
    Used,
    Ignored,
    /// Tags say to leave it out.
    Tagged,
    /// With the type of the issue, and the namespace that has it.
    Unused(&'static str, Option<String>),
}

impl Finder<'_> {
    fn check(&self, export: &Export) -> Verdict {
        if is_public(&export.tags) {
            return Verdict::Ignored;
        }
        if self.settings.is_exempt(&export.tags) || self.settings.is_ignored(&export.tags) {
            return Verdict::Tagged;
        }
        let node = &self.graph.nodes[self.file];
        if node.links.is_some() {
            let found = self
                .graph
                .find(self.file, &export.name, self.includes_entries, false);
            if let Some(entry) = found.entry {
                let exports = &self.graph.nodes[entry].module.exports;
                let mut exports = exports
                    .iter()
                    .filter(|other| found.exported_as.contains(&other.name));
                let is_tagged = |other: &Export| {
                    let [_, without] = &self.settings.tags;
                    is_public(&other.tags) || without.iter().any(|tag| other.tags.contains(tag))
                };
                if !self.includes_entries || !found.is_used && exports.any(is_tagged) {
                    return Verdict::Ignored;
                }
            }
            if found.is_used {
                return Verdict::Used;
            }
        }
        let is_used_in_file = export.is_used_in_file && self.used_in_file.has(export.kind)
            || export.is_named_in_file && self.used_in_file.is_off();
        let is_used = |file: &File| self.graph.find(*file, &export.name, true, false).is_used;
        if is_used_in_file
            || export.is_registered
            || node.is_entry && node.declares.iter().any(is_used)
            || self.is_needed(export, &mut HashSet::new())
        {
            return Verdict::Ignored;
        }
        let (is_in_namespace, namespace) = self.graph.is_only_in_namespace(self.file, &export.name);
        let is_type = export.is_type();
        let kind = match (is_in_namespace, is_type) {
            (false, true) => "types",
            (false, false) => "exports",
            (true, true) => "nsTypes",
            (true, false) => "nsExports",
        };
        Verdict::Unused(kind, namespace)
    }

    /// Whether the type of a used export needs it.
    fn is_needed(&self, export: &Export, seen: &mut HashSet<String>) -> bool {
        let exports = &self.graph.nodes[self.file].module.exports;
        export.needed_by.iter().any(|name| {
            let Some(other) = exports.iter().find(|other| other.name == *name) else {
                return false;
            };
            if other.is_type() && !self.used_in_file.has(other.kind) {
                return false;
            }
            other.is_used_in_file && self.used_in_file.has(other.kind)
                || other.is_registered
                || self
                    .graph
                    .find(self.file, name, self.includes_entries, false)
                    .is_used
                || seen.insert(name.clone()) && self.is_needed(other, seen)
        })
    }

    /// The tags of an export that say to leave it out, although something uses it. Tags
    /// that hide unused members do make a difference.
    fn needless_tags<'e>(&self, export: &'e Export) -> Vec<(String, &'e String)> {
        if self.graph.nodes[self.file].links.is_none() {
            return Vec::new();
        }
        let found = self
            .graph
            .find(self.file, &export.name, self.includes_entries, false);
        if !found.is_used && !self.is_needed(export, &mut HashSet::new()) {
            return Vec::new();
        }
        let members = match found.is_used {
            true => self.members(export),
            false => Members::default(),
        };
        let mut found = self.needless_member_tags(export, &members);
        if members.unused.is_empty() {
            let tags = export.tags.iter().filter(|tag| {
                self.settings.leaves_out(tag) || self.settings.is_production && *tag == "@internal"
            });
            found.extend(tags.map(|tag| (export.name.clone(), tag)));
        }
        found
    }

    fn needless_member_tags<'e>(
        &self,
        export: &Export,
        members: &Members<'e>,
    ) -> Vec<(String, &'e String)> {
        let members = members.tagged.iter().flat_map(|member| {
            let tags = member.tags.iter();
            let tags = tags.filter(|tag| self.settings.leaves_out(tag));
            tags.map(|tag| (format!("{}.{}", export.name, member.name), tag))
        });
        members.collect()
    }

    fn members<'e>(&self, export: &'e Export) -> Members<'e> {
        let is_enum = export.kind == "enum";
        let kind = if is_enum {
            "enumMembers"
        } else {
            "namespaceMembers"
        };
        let links = self.graph.nodes[self.file].links.as_ref();
        // Something else gets the whole object.
        let is_passed_on = links.is_some_and(|links| links.members.contains(&export.name));
        if export.members.is_empty()
            || !self.settings.has(kind)
            || is_passed_on && !self.settings.has("nsTypes")
            || self.graph.is_enumerated(self.file, &export.name)
        {
            return Members::default();
        }
        let prefix = format!("{}.", export.name);
        let has_member = links.is_some_and(|links| {
            links
                .members
                .iter()
                .any(|member| member.starts_with(&prefix))
        });
        if is_enum && is_passed_on && !has_member {
            return Members::default();
        }
        let mut members = Members::default();
        for member in &export.members {
            let mut ignored = self.ignored_members.iter();
            if ignored.any(|pattern| pattern.is_match(&member.name))
                || self.settings.is_exempt(&member.tags)
                || member.is_used_in_file
            {
                continue;
            }
            let path = format!("{prefix}{}", member.name);
            let is_used = self.graph.find(self.file, &path, true, true).is_used;
            match (is_used, self.settings.is_ignored(&member.tags)) {
                (false, false) => members.unused.push(member),
                (true, true) => members.tagged.push(member),
                _ => {}
            }
        }
        members
    }
}

/// Files whose issues aren't reported.
pub struct Ignored {
    all: Globs,
    by_kind: BTreeMap<String, Globs>,
    /// The files with issues that `ignore` and `ignoreFiles` left out.
    left_out: [RefCell<HashSet<String>>; 2],
}

impl Ignored {
    pub fn new(config: &Config, workspaces: &[Workspace]) -> Self {
        let mut patterns: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (pattern, kinds) in config.ignored_issues(workspaces) {
            for kind in kinds {
                patterns.entry(kind).or_default().push(pattern.clone());
            }
        }
        let patterns_of = |key: &str| {
            let ignored = config.ignored(workspaces, key).into_iter();
            ignored.map(|ignored| ignored.pattern).collect::<Vec<_>>()
        };
        let files = patterns_of("ignoreFiles");
        let mut by_kind: BTreeMap<String, Globs> = patterns
            .into_iter()
            .map(|(kind, patterns)| (kind, Globs::new(patterns)))
            .collect();
        if !files.is_empty() {
            let globs = Globs::new(files).or_everything_else();
            by_kind.insert("ignoreFiles".to_string(), globs);
        }
        Self {
            all: Globs::new(patterns_of("ignore")).or_everything_else(),
            by_kind,
            left_out: Default::default(),
        }
    }

    pub fn has(&self, kind: &str, file: &str) -> bool {
        let is_in = |kind: &str| {
            self.by_kind
                .get(kind)
                .is_some_and(|globs| globs.matches(file))
        };
        let leave_out = |index: usize| {
            self.left_out[index].borrow_mut().insert(file.to_string());
            true
        };
        self.all.matches(file) && leave_out(0)
            || kind == "files" && is_in("ignoreFiles") && leave_out(1)
            || is_in(kind)
    }

    /// Whether the pattern for `ignore` or `ignoreFiles` left out an issue.
    pub fn is_needed(&self, key: &str, pattern: &Glob) -> bool {
        let files = self.left_out[usize::from(key == "ignoreFiles")].borrow();
        files.iter().any(|file| pattern.matches(file))
    }
}
