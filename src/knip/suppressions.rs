//! Leaves out known issues, which are in a file of the project.

use std::{
    collections::{BTreeSet, HashSet},
    fs,
    path::Path,
};

use serde_json::{json, Map, Value};

use super::{
    config::Mode,
    issues::{Issue, Settings, KINDS},
    path::{join, relative},
};

/// What the command line says about suppressions.
#[derive(Default)]
pub struct Options {
    pub location: Option<String>,
    pub is_off: bool,
    pub suppresses_all: bool,
    pub prunes: bool,
    /// Whether to fail if the file is out of date.
    pub checks: bool,
}

pub struct Scope<'s> {
    pub root: &'s str,
    /// All files that are part of the report.
    pub files: &'s HashSet<String>,
    pub settings: &'s Settings,
}

/// What is left to do after the suppressions.
pub enum Outcome {
    /// Only the file was updated.
    Written(String),
    Report {
        suppressed: Vec<Issue>,
        /// How many suppressions aren't needed anymore.
        stale: usize,
    },
}

/// The suppressions by file, type of issue and symbol. The value of a symbol is
/// up to the user.
type Suppressions = Map<String, Value>;

/// Moves the suppressed ones out of the issues, or updates the file.
pub fn apply(
    issues: &mut Vec<Issue>,
    options: &Options,
    mode: Mode,
    scope: &Scope,
) -> Result<Outcome, String> {
    let location = options.location.as_deref().unwrap_or(match mode {
        Mode::All => ".knip-suppressions.json",
        Mode::Production => ".knip-suppressions.production.json",
        Mode::Strict => ".knip-suppressions.strict.json",
    });
    let path = join(scope.root, location);
    if options.suppresses_all {
        let mut all = generate(issues, scope);
        if let Some(existing) = read(&path, location)? {
            let kept = prune(&existing, &all, scope);
            merge(&mut all, kept);
        }
        write(&path, &all)?;
        let message = format!("Suppressions written to {location}");
        return Ok(Outcome::Written(message));
    }
    let existing = match options.is_off {
        true => None,
        false => read(&path, location)?,
    };
    let Some(existing) = existing else {
        return Ok(Outcome::Report {
            suppressed: Vec::new(),
            stale: 0,
        });
    };

    let is_suppressed = |issue: &Issue| {
        scope.settings.is_error(issue.kind)
            && entry(&existing, &issue.file, issue.kind)
                .is_some_and(|symbols| symbols.contains_key(&key_of(issue, scope.root)))
    };
    let (suppressed, rest) = std::mem::take(issues).into_iter().partition(is_suppressed);
    *issues = rest;
    let updated = prune(&existing, &generate(&suppressed, scope), scope);
    let stale = count(&existing) - count(&updated);
    if !options.prunes {
        return Ok(Outcome::Report { suppressed, stale });
    }
    if stale > 0 || existing.len() != updated.len() {
        write(&path, &updated)?;
    }
    let noun = if stale == 1 {
        "suppression"
    } else {
        "suppressions"
    };
    let message = format!("Pruned {stale} {noun} from {location}");
    Ok(Outcome::Written(message))
}

fn read(path: &str, location: &str) -> Result<Option<Suppressions>, String> {
    if !Path::new(path).exists() {
        return Ok(None);
    }
    let failed =
        |reason: String| format!("Error parsing suppressions file {location}\nReason: {reason}");
    let source = fs::read_to_string(path).map_err(|error| failed(error.to_string()))?;
    let data: Value = serde_json::from_str(&source).map_err(|error| failed(error.to_string()))?;
    let version = data.get("version").filter(|version| version.is_number());
    let is_supported = version.and_then(Value::as_f64) == Some(1.0);
    let reason = match (version, data.get("suppressions")) {
        (Some(_), Some(Value::Object(suppressions))) if is_supported => {
            return Ok(Some(suppressions.clone()));
        }
        (Some(version), _) if !is_supported => {
            format!("Unsupported version {version}. Expected version 1.")
        }
        _ => "Expected an object with version 1 and a suppressions object.".to_string(),
    };
    Err(format!("Invalid suppressions file {location}. {reason}"))
}

fn write(path: &str, suppressions: &Suppressions) -> Result<(), String> {
    fs::write(path, to_text(suppressions))
        .map_err(|error| format!("Unable to write {path}: {error}"))
}

/// The name of the issue in the file, which stays the same in another checkout.
fn key_of(issue: &Issue, root: &str) -> String {
    let symbol = &issue.symbol;
    match (issue.kind, &issue.parent) {
        ("unresolved", _) if Path::new(symbol).is_absolute() => {
            let path = join("", symbol);
            relative(root, &path).map_or_else(|| symbol.clone(), |path| format!("file:./{path}"))
        }
        // The parent is the namespace that has it, which can be any.
        ("exports" | "types" | "nsExports" | "nsTypes", _) | (_, None) => symbol.clone(),
        (_, Some(parent)) => format!("{parent}.{symbol}"),
    }
}

fn entry<'s>(suppressions: &'s Suppressions, file: &str, kind: &str) -> Option<&'s Suppressions> {
    suppressions.get(file)?.get(kind)?.as_object()
}

/// The types of issues for the file, without those that don't exist.
fn by_kind(kinds: &Value) -> impl Iterator<Item = (&'static str, &Suppressions)> {
    let kinds = KINDS
        .iter()
        .map(move |(kind, _)| (*kind, kinds.get(kind).and_then(Value::as_object)));
    kinds.filter_map(|(kind, symbols)| Some((kind, symbols?)))
}

/// Adds a symbol, unless it is there already.
fn add(suppressions: &mut Suppressions, [file, kind, symbol]: [&str; 3], value: &Value) {
    let mut found = suppressions;
    for key in [file, kind] {
        let next = found.entry(key).or_insert_with(|| json!({}));
        let Some(next) = next.as_object_mut() else {
            return;
        };
        found = next;
    }
    found.entry(symbol).or_insert_with(|| value.clone());
}

fn generate(issues: &[Issue], scope: &Scope) -> Suppressions {
    let mut suppressions = Suppressions::new();
    for issue in issues {
        if scope.settings.is_error(issue.kind) {
            let key = key_of(issue, scope.root);
            add(
                &mut suppressions,
                [&issue.file, issue.kind, &key],
                &json!({}),
            );
        }
    }
    suppressions
}

/// Adds `existing` with what the user wrote about each symbol.
fn merge(suppressions: &mut Suppressions, existing: Suppressions) {
    for (file, mut kinds) in existing {
        let Some(new) = suppressions.get_mut(&file).and_then(Value::as_object_mut) else {
            suppressions.insert(file, kinds);
            continue;
        };
        for (kind, symbols) in kinds.as_object_mut().into_iter().flatten() {
            let new = new.entry(kind.clone()).or_insert_with(|| json!({}));
            if let (Some(new), Some(symbols)) = (new.as_object_mut(), symbols.as_object_mut()) {
                new.append(symbols);
            }
        }
    }
}

/// Removes what isn't in `current`, unless this run can't know.
fn prune(existing: &Suppressions, current: &Suppressions, scope: &Scope) -> Suppressions {
    let mut pruned = Suppressions::new();
    for (file, kinds) in existing {
        let path = join(scope.root, file);
        let is_known = scope.files.contains(&path) || !Path::new(&path).exists();
        let mut kept = Suppressions::new();
        for (kind, symbols) in by_kind(kinds) {
            if !is_known || !scope.settings.is_error(kind) {
                kept.insert(kind.to_string(), json!(symbols));
                continue;
            }
            let current = entry(current, file, kind);
            let is_current =
                |symbol: &String| current.is_some_and(|current| current.contains_key(symbol));
            let symbols = symbols.iter().filter(|(symbol, _)| is_current(symbol));
            let symbols: Suppressions = symbols
                .map(|(symbol, value)| (symbol.clone(), value.clone()))
                .collect();
            if !symbols.is_empty() {
                kept.insert(kind.to_string(), json!(symbols));
            }
        }
        if !kept.is_empty() {
            pruned.insert(file.clone(), json!(kept));
        }
    }
    pruned
}

fn count(suppressions: &Suppressions) -> usize {
    let kinds = suppressions.values().filter_map(Value::as_object).flatten();
    kinds
        .filter_map(|(_, symbols)| symbols.as_object())
        .map(Map::len)
        .sum()
}

/// One line for each symbol in a fixed order, so that merges rarely conflict.
fn to_text(suppressions: &Suppressions) -> String {
    let mut text = "{\n  \"version\": 1,\n  \"suppressions\": ".to_string();
    write_map(&mut text, suppressions, 1);
    text.push_str("\n}\n");
    text
}

fn write_map(text: &mut String, map: &Suppressions, level: usize) {
    let indent = "  ".repeat(level);
    // The order of JavaScript.
    let keys = map
        .keys()
        .map(|key| (key.encode_utf16().collect::<Vec<_>>(), key));
    text.push('{');
    for (index, (_, key)) in keys.collect::<BTreeSet<_>>().into_iter().enumerate() {
        let separator = if index > 0 { "," } else { "" };
        text.push_str(&format!("{separator}\n{indent}  {}: ", json!(key)));
        match (&map[key], level) {
            (Value::Object(map), 1 | 2) => write_map(text, map, level + 1),
            (value, _) => text.push_str(&value.to_string()),
        }
    }
    text.push_str(&format!("\n{indent}}}"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_sorted_lines() {
        let suppressions = json!({
            "b.js": { "types": { "T": {} }, "exports": { "b": {}, "a": { "until": { "y": 1 } } } },
            "a.js": { "files": { "a.js": {} } },
        });
        let expected = r#"{
  "version": 1,
  "suppressions": {
    "a.js": {
      "files": {
        "a.js": {}
      }
    },
    "b.js": {
      "exports": {
        "a": {"until":{"y":1}},
        "b": {}
      },
      "types": {
        "T": {}
      }
    }
  }
}
"#;
        assert_eq!(to_text(suppressions.as_object().unwrap()), expected);
        let empty = "{\n  \"version\": 1,\n  \"suppressions\": {\n  }\n}\n";
        assert_eq!(to_text(&Map::new()), empty);
    }
}
