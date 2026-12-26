//! Finds unused entries of catalogs, and references to missing ones.

use std::{
    collections::{BTreeSet, HashSet},
    fs,
};

use serde_json::Value;

use super::{
    config::Workspace,
    issues::Issue,
    lines::Position,
    manifest::{locate, locate_in_yaml, locate_pair},
    path::{join, relative},
    resolve::package_of,
};
use crate::value::parse_yaml;

/// The name of the catalog, and of the package.
type Entry = (String, String);

struct Reference {
    entry: Entry,
    /// What the version is for, such as `react>react-dom@18`.
    selector: String,
}

/// A file with catalogs.
struct Source {
    file: String,
    entries: BTreeSet<Entry>,
    overrides: Vec<Reference>,
}

pub fn find_issues(root: &str, workspaces: &[Workspace], scripts: Vec<Entry>) -> Vec<Issue> {
    let manifest = workspaces.iter().find(|workspace| workspace.name == ".");
    let Some(manifest) = manifest.map(|workspace| &workspace.manifest) else {
        return Vec::new();
    };
    let sources = read_sources(root, manifest);
    let exists = |entry: &Entry| sources.iter().any(|source| source.entries.contains(entry));
    let overrides = sources.iter().flat_map(|source| &source.overrides);
    let overrides = overrides.map(|found| found.entry.clone());
    let mut used: HashSet<Entry> = overrides.chain(scripts).collect();

    let mut issues = Vec::new();
    for workspace in workspaces {
        let get = |key: &str| workspace.manifest.get(key);
        let mut references: Vec<Reference> = [
            "dependencies",
            "devDependencies",
            "peerDependencies",
            "optionalDependencies",
            "resolutions",
        ]
        .iter()
        .flat_map(|key| get(key).and_then(Value::as_object).into_iter().flatten())
        .filter_map(|(name, version)| to_reference(name, name, version))
        .collect();
        if workspace.name == "." {
            references.extend(overrides_of(get("pnpm")));
        }
        if references.is_empty() {
            continue;
        }
        let file = join(&workspace.dir, "package.json");
        let source = fs::read_to_string(&file).unwrap_or_default();
        for Reference { entry, selector } in references {
            if !exists(&entry) {
                let version = match entry.0.as_str() {
                    "default" => "catalog:".to_string(),
                    name => format!("catalog:{name}"),
                };
                let position = locate_pair(&source, &selector, &version);
                issues.push(to_issue("catalogReferences", root, &file, &entry, position));
            }
            used.insert(entry);
        }
    }

    for Source {
        file,
        entries,
        overrides,
    } in &sources
    {
        let source = fs::read_to_string(file).unwrap_or_default();
        let is_yaml = file.ends_with("yaml") || file.ends_with("yml");
        for entry in entries.iter().filter(|entry| !used.contains(entry)) {
            let (catalog, name) = (entry.0.as_str(), entry.1.as_str());
            let path: &[&str] = match catalog {
                "default" => &["catalog", name],
                _ => &["catalogs", catalog, name],
            };
            let position = match is_yaml {
                true => locate_in_yaml(&source, path),
                false => {
                    let found = locate(&source, path);
                    let found =
                        found.or_else(|| locate(&source, &[&["workspaces"], path].concat()));
                    // Here the position is that of the quote.
                    found.map(|found| Position {
                        offset: found.offset - 1,
                        column: found.column - 1,
                        ..found
                    })
                }
            };
            issues.push(to_issue("catalog", root, file, entry, position));
        }
        for Reference { entry, selector } in overrides {
            if !exists(entry) {
                let position = locate_in_yaml(&source, &["overrides", selector]);
                issues.push(to_issue("catalogReferences", root, file, entry, position));
            }
        }
    }
    issues
}

fn to_issue(
    kind: &'static str,
    root: &str,
    file: &str,
    (catalog, name): &Entry,
    position: Option<Position>,
) -> Issue {
    Issue {
        workspace: None,
        kind,
        file: relative(root, file).unwrap_or(file).to_string(),
        symbol: name.clone(),
        parent: Some(catalog.clone()),
        symbol_kind: "unknown",
        position: position.unwrap_or_default(),
        symbols: Vec::new(),
    }
}

fn read_sources(root: &str, manifest: &Value) -> Vec<Source> {
    let read = |name: &str| {
        let file = join(root, name);
        let source = fs::read_to_string(&file).ok()?;
        Some((file, parse_yaml(&source).unwrap_or_default()))
    };
    let pnpm = read("pnpm-workspace.yaml");
    let (file, value) = match pnpm.or_else(|| read(".yarnrc.yml")) {
        Some(found) => found,
        None => (join(root, "package.json"), Value::Null),
    };
    let find = |key: &str| {
        let places = [Some(&value), Some(manifest), manifest.get("workspaces")];
        let mut places = places.into_iter().flatten();
        places.find_map(|place| place.get(key).filter(|found| !found.is_null()))
    };
    let mut sources = vec![Source {
        entries: entries_of(find("catalog"), find("catalogs")),
        overrides: match file.ends_with("pnpm-workspace.yaml") {
            true => overrides_of(Some(&value)),
            false => Vec::new(),
        },
        file,
    }];
    let included = value.get("include").and_then(Value::as_object);
    for (name, _) in included.into_iter().flatten() {
        if let (true, Some((file, value))) = (name.starts_with('.'), read(name)) {
            sources.push(Source {
                file,
                entries: entries_of(value.get("catalog"), value.get("catalogs")),
                overrides: overrides_of(Some(&value)),
            });
        }
    }
    sources
}

fn entries_of(catalog: Option<&Value>, catalogs: Option<&Value>) -> BTreeSet<Entry> {
    let named = catalogs.and_then(Value::as_object).into_iter().flatten();
    let named = named.map(|(name, catalog)| (name.as_str(), catalog));
    let catalogs = catalog
        .map(|catalog| ("default", catalog))
        .into_iter()
        .chain(named);
    let entries = catalogs.flat_map(|(name, catalog)| {
        let packages = catalog.as_object().into_iter().flatten();
        packages.map(move |(package, _)| (name.to_string(), package.clone()))
    });
    entries.collect()
}

fn to_reference(selector: &str, package: &str, version: &Value) -> Option<Reference> {
    let catalog = match version.as_str()?.strip_prefix("catalog:")? {
        "" => "default",
        name => name,
    };
    Some(Reference {
        entry: (catalog.to_string(), package.to_string()),
        selector: selector.to_string(),
    })
}

fn overrides_of(value: Option<&Value>) -> Vec<Reference> {
    let overrides = value.and_then(|value| value.get("overrides")?.as_object());
    let overrides = overrides.into_iter().flatten();
    let found = overrides.filter_map(|(selector, version)| {
        to_reference(selector, package_of(overridden(selector))?, version)
    });
    found.collect()
}

/// The package that a selector such as `a@1>b@2:peer` is about.
fn overridden(selector: &str) -> &str {
    let mut arrows = selector.match_indices('>').map(|(at, _)| at);
    // In `a@>1`, it belongs to the version.
    let arrow = arrows.find(|at| *at > 0 && !selector[..*at].ends_with([' ', '|', '@']));
    let target = selector[arrow.map_or(0, |at| at + 1)..].trim();
    let kinds = [":optional", ":peer", ":prod"];
    let mut kinds = kinds.iter().filter_map(|kind| target.strip_suffix(kind));
    kinds.next().unwrap_or(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_selectors() {
        let find = |selector| package_of(overridden(selector));
        assert_eq!(find("a@^1"), Some("a"));
        assert_eq!(find("foo>@b/ar@>=1"), Some("@b/ar"));
        assert_eq!(find("foo@3 || >=2>kleur"), Some("kleur"));
        assert_eq!(find("foo> zod:peer "), Some("zod"));
    }
}
