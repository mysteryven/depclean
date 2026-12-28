//! The report for people.

use std::collections::BTreeMap;

use serde_json::{json, Map, Value};

use super::{
    color::Colors,
    config::Config,
    files::Report,
    issues::{Issue, Settings, KINDS},
    lines::Position,
    path::{join, relative},
};

/// `commands` remove the unused dependencies, and `scripts` are the ones that run
/// code when they are installed.
pub fn to_text(
    report: &Report,
    config: &Config,
    commands: &[String],
    scripts: &[String],
    colors: Colors,
) -> String {
    let codes = |lines: &[String]| {
        let lines = lines.iter().map(|line| format!("  {}", colors.code(line)));
        lines.collect::<Vec<_>>().join("\n")
    };
    let mut parts = Vec::new();
    let config_file = config.file.as_ref();
    let config_file = config_file.map(|file| file.rsplit('/').next().unwrap_or(file));
    for (kind, title) in KINDS {
        let issues = report.issues.iter().filter(|issue| issue.kind == kind);
        let lines = to_lines(kind, issues);
        if !lines.is_empty() {
            let title = colors.title(&format!("{title} ({})", lines.len()));
            parts.push(format!("{title}\n{}", align(&lines, colors)));
        }
    }
    let has_unused = |issue: &Issue| matches!(issue.kind, "dependencies" | "devDependencies");
    if report.issues.iter().any(has_unused) {
        if !scripts.is_empty() {
            parts.push(format!(
                "{} nothing uses these, but they run code whenever they are installed:\n  {}",
                colors.warning("Warning:"),
                scripts.join("\n  ")
            ));
        }
        let start = match commands {
            [] => "Remove them, or".to_string(),
            commands => format!("Remove them:\n{}\n\nOr", codes(commands)),
        };
        parts.push(match config_file {
            Some(file) => format!("{start} keep one with \"ignoreDependencies\" in {file}"),
            None => format!(
                "{start} keep one with this in package.json:\n  {}",
                colors.code("\"depclean\": { \"ignoreDependencies\": [\"name\"] }")
            ),
        });
        if !report.is_installed {
            parts.push(format!(
                "{} the packages aren't installed, so some of these can be in use. Install \
                 them first for a better result.",
                colors.warning("Note:")
            ));
        }
    }
    if let Some(file) = config_file.filter(|_| !config.is_readable) {
        parts.push(format!(
            "{} {file} was left out, because its settings aren't constant.",
            colors.warning("Note:")
        ));
    }
    parts.join("\n\n")
}

/// The form that Knip has: a list of files with their issues.
pub fn to_json(report: &Report, settings: &Settings) -> String {
    let mut kinds: Vec<&str> = KINDS.map(|(kind, _)| kind).to_vec();
    kinds.retain(|kind| settings.has(kind));
    kinds.sort_unstable();
    let mut files: Map<String, Value> = Map::new();
    for (kind, _) in KINDS {
        for issue in report.issues.iter().filter(|issue| issue.kind == kind) {
            let file = files.entry(&issue.file).or_insert_with(|| {
                let mut file = json!({ "file": issue.file });
                kinds.iter().for_each(|kind| file[*kind] = json!([]));
                file
            });
            if let Some(Value::Array(items)) = file.get_mut(kind) {
                items.push(item_of(issue));
            }
        }
    }
    let files: Vec<Value> = files.into_iter().map(|(_, file)| file).collect();
    json!({ "issues": files, "suppressed": [] }).to_string()
}

fn item_of(issue: &Issue) -> Value {
    let to_item = |name: &str, position: &Position| {
        let mut item = json!({ "name": name });
        if position.line > 0 {
            item["line"] = json!(position.line);
            item["col"] = json!(position.column);
            if !issue.kind.starts_with("catalog") {
                item["pos"] = json!(position.offset);
            }
        }
        item
    };
    if matches!(issue.kind, "duplicates" | "cycles") {
        let symbols = issue.symbols.iter().map(|symbol| {
            let mut item = to_item(&symbol.name, &symbol.position);
            if let Some((kind, specifier)) = &symbol.import {
                item["kind"] = json!(kind);
                item["specifier"] = json!(specifier);
            }
            item
        });
        return symbols.collect();
    }
    let mut item = to_item(&issue.symbol, &issue.position);
    if let Some(parent) = &issue.parent {
        item["namespace"] = json!(parent);
    }
    item
}

/// Commands for GitHub, which shows the issues in the changes of a pull request. See
/// https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-commands.
pub fn to_annotations(
    report: &Report,
    settings: &Settings,
    root: &str,
    repository: &str,
) -> String {
    let mut text = String::new();
    for (kind, title) in KINDS {
        let level = match settings.severity(kind) {
            "error" => "error",
            _ => "warning",
        };
        for issue in report.issues.iter().filter(|issue| issue.kind == kind) {
            let path = join(root, &issue.file);
            let file = escape(relative(repository, &path).unwrap_or(&path));
            let place = match issue.position.line {
                0 => String::new(),
                line => format!(",line={line},col={}", issue.position.column),
            };
            let name = escape(&name_of(issue));
            text += &format!("\n::{level} file={file}{place},title={title}::{name}");
        }
    }
    text
}

fn escape(text: &str) -> String {
    let marks = [
        ('%', "%25"),
        ('\r', "%0D"),
        ('\n', "%0A"),
        (':', "%3A"),
        (',', "%2C"),
    ];
    marks.iter().fold(text.to_string(), |text, (mark, code)| {
        text.replace(*mark, code)
    })
}

/// What each issue is about, and where. A package that many files use is there once.
fn to_lines<'r>(kind: &str, issues: impl Iterator<Item = &'r Issue>) -> Vec<(String, String)> {
    let mut lines = Vec::new();
    let mut groups: BTreeMap<&str, Vec<&Issue>> = BTreeMap::new();
    for issue in issues {
        match kind {
            "files" => lines.push((issue.file.clone(), String::new())),
            "unlisted" | "binaries" => groups.entry(&issue.symbol).or_default().push(issue),
            _ => lines.push((name_of(issue), place_of(issue))),
        }
    }
    lines.extend(groups.into_iter().map(|(name, issues)| {
        let place = place_of(issues[0]);
        let place = match issues.len() - 1 {
            0 => place,
            more => format!("{place} and {more} more"),
        };
        (name.to_string(), place)
    }));
    lines
}

fn name_of(issue: &Issue) -> String {
    match &issue.parent {
        Some(parent) => format!("{parent}.{}", issue.symbol),
        None => issue.symbol.clone(),
    }
}

/// In a form that editors and terminals can open.
fn place_of(Issue { file, position, .. }: &Issue) -> String {
    match position.line {
        0 => file.clone(),
        line => format!("{file}:{line}:{}", position.column),
    }
}

/// Puts the places in a column.
fn align(lines: &[(String, String)], colors: Colors) -> String {
    let widths = lines.iter().map(|(name, _)| name.chars().count());
    let width = widths.filter(|width| *width <= 40).max().unwrap_or(0);
    let lines = lines.iter().map(|(name, place)| {
        if place.is_empty() {
            return format!("  {}", colors.name(name));
        }
        // Codes for colors would count as characters.
        let space = " ".repeat(width.saturating_sub(name.chars().count()));
        format!("  {}{space}  {}", colors.name(name), colors.place(place))
    });
    lines.collect::<Vec<_>>().join("\n")
}
