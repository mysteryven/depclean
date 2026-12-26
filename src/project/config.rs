//! The configuration, and the workspaces it applies to.

use std::{collections::BTreeMap, fs, path::Path, sync::LazyLock};

use serde_json::{Map, Value};

use super::{
    compilers::Compilers,
    glob::{escape, is_glob, Glob, Globs},
    path::{dirname, extension, join, relative, to_text},
    tsconfig, validate,
};
use crate::{
    package::{read_json, resolve_module},
    value,
};

const LOCATIONS: &[&str] = &[
    "knip.json",
    "knip.jsonc",
    ".knip.json",
    ".knip.jsonc",
    "knip.ts",
    "knip.js",
    "knip.config.ts",
    "knip.config.js",
];

pub const EXTENSIONS: &[&str] = &[".js", ".mjs", ".cjs", ".jsx", ".ts", ".tsx", ".mts", ".cts"];

/// Which code to look at.
#[derive(Clone, Copy, Default, PartialEq)]
pub enum Mode {
    #[default]
    All,
    /// Without tests, tools and the like.
    Production,
    /// Like that, and workspaces have to list everything they use themselves.
    Strict,
}

impl Mode {
    pub fn is_production(self) -> bool {
        self != Self::All
    }

    pub fn is_strict(self) -> bool {
        self == Self::Strict
    }
}

pub struct Config {
    pub mode: Mode,
    raw: Map<String, Value>,
    /// The path of the file, unless it is `package.json`.
    pub file: Option<String>,
    /// Where the configuration is, for people.
    pub place: String,
    /// Whether the file has settings that can be known without running it.
    pub is_readable: bool,
}

/// A pattern for files to leave out.
pub struct IgnoredFiles {
    /// Relative to the root.
    pub pattern: String,
    /// As it is in the configuration.
    pub given: String,
    /// The workspace that has it, unless it's at the top of the configuration.
    pub workspace: Option<String>,
    pub config_key: Option<String>,
}

pub struct Workspace {
    /// Relative to the root, which is `.`.
    pub name: String,
    /// The key of its configuration, unless that is its name.
    pub config_key: Option<String>,
    pub dir: String,
    pub manifest: Value,
    pub entry: Vec<String>,
    /// Whether the configuration says what the entries are.
    pub has_own_entries: bool,
    pub project: Vec<String>,
    pub paths: Map<String, Value>,
    pub compilers: Compilers,
    /// The configuration, with the one of the root for what it doesn't have.
    settings: Map<String, Value>,
    /// Whether to report files that only `exports` names.
    pub reports_subpaths: bool,
    /// Patterns for other workspaces in this one, which it leaves alone.
    pub negated: Vec<String>,
    /// The root stays when it's ignored, because others need its `package.json`.
    pub is_included: bool,
    /// Patterns for workspaces in this one that aren't looked at. Those with a
    /// `!` are for exceptions.
    pub ignored: Vec<String>,
}

impl Config {
    /// Reads `given`, or the first file that is in one of the usual places.
    pub fn read(
        root: &str,
        manifest: &Value,
        given: Option<&str>,
        mode: Mode,
    ) -> Result<Self, String> {
        let files = match given {
            Some(file) => vec![join(root, file)],
            None => LOCATIONS.iter().map(|name| join(root, name)).collect(),
        };
        let found = files.into_iter().find(|file| Path::new(file).is_file());
        if let (Some(file), None, None) = (given, &found, manifest.get("knip")) {
            return Err(format!("Unable to find {file} or package.json#knip"));
        }
        let Some(file) = found else {
            let mut keys = ["depclean", "knip"].iter();
            let found = keys.find_map(|key| Some((key, manifest.get(key)?.as_object()?)));
            let (key, raw) = found.unzip();
            raw.map_or(Ok(()), validate::check)?;
            let place = key.map(|key| format!("package.json → {key}"));
            return Ok(Self {
                mode,
                raw: raw.cloned().unwrap_or_default(),
                file: None,
                place: place.unwrap_or_default(),
                is_readable: true,
            });
        };
        let source = fs::read_to_string(&file).map_err(|error| format!("{file}: {error}"))?;
        let load = |name: &str, parse: fn(&str) -> Option<Value>| match parse(&source) {
            Some(Value::Object(raw)) => validate::check(&raw).map(|()| Some(Value::Object(raw))),
            Some(_) => Err(format!("Expected an object as configuration from {file}")),
            None => Err(format!("Error loading {file}: invalid {name}")),
        };
        // Code can have settings that aren't known without running it.
        let parsed = match extension(&file) {
            ".json" | ".jsonc" => load("JSON", value::parse_json)?,
            ".yaml" | ".yml" => load("YAML", value::parse_yaml)?,
            _ => {
                let paths = LazyLock::new(|| {
                    let config = tsconfig::read(root);
                    config.map_or(Vec::new(), |config| config.paths)
                });
                let find_module = |specifier: &str| {
                    let mut targets = tsconfig::targets_of(&paths, specifier);
                    targets.find_map(|(target, rest)| {
                        resolve_module(Path::new(&target.replacen('*', rest, 1)))
                    })
                };
                value::parse_module_with(Path::new(&file), &source, &find_module)
            }
        };
        let raw = match parsed {
            Some(Value::Object(raw)) => Some(raw),
            _ => None,
        };
        Ok(Self {
            mode,
            is_readable: raw.is_some(),
            raw: raw.unwrap_or_default(),
            place: relative(root, &file).unwrap_or(&file).to_string(),
            file: Some(file),
        })
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.raw.get(key)
    }

    pub fn list(&self, key: &str) -> Vec<String> {
        list(self.raw.get(key)).unwrap_or_default()
    }

    /// The patterns for files to leave out, those at the top first.
    pub fn ignored<'w>(
        &self,
        workspaces: impl IntoIterator<Item = &'w Workspace>,
        key: &str,
    ) -> Vec<IgnoredFiles> {
        let top = self.list(key).into_iter().map(|given| IgnoredFiles {
            pattern: given.clone(),
            given,
            workspace: None,
            config_key: None,
        });
        let own = workspaces.into_iter().flat_map(|workspace| {
            let ignored = list(self.for_workspace(&workspace.name).get(key));
            let ignored = ignored.unwrap_or_default().into_iter();
            ignored.map(|given| IgnoredFiles {
                pattern: in_dir(&workspace.name, &given),
                given,
                workspace: Some(workspace.name.clone()),
                config_key: workspace.config_key.clone(),
            })
        });
        top.chain(own).collect()
    }

    /// What a workspace says to ignore, such as `ignoreUnresolved`, with the key of
    /// its configuration. For the root that includes what is at the top.
    pub fn ignored_names(&self, workspace: &str, key: &str) -> Vec<(&Value, Option<&str>)> {
        let own = self.for_workspace(workspace).get(key);
        let own = own.map(|items| (items, self.config_key(workspace)));
        let has_top = workspace == "." && self.raw.contains_key("workspaces");
        let top = self.raw.get(key).filter(|_| has_top);
        let lists = own.into_iter().chain(top.map(|items| (items, None)));
        let names = lists.flat_map(|(items, config_key)| {
            let items = items.as_array().into_iter().flatten();
            items.map(move |item| (item, config_key))
        });
        names.filter(|(name, _)| *name != "").collect()
    }

    /// The types of issues to leave out for a pattern, relative to the root.
    pub fn ignored_issues(&self, workspaces: &[Workspace]) -> Vec<(String, Vec<String>)> {
        let mut found = Vec::new();
        let mut add = |dir: &str, ignored: Option<&Value>| {
            for (pattern, kinds) in ignored.and_then(Value::as_object).into_iter().flatten() {
                let kinds = list(Some(kinds)).unwrap_or_default();
                found.push((in_dir(dir, pattern), kinds));
            }
        };
        add(".", self.raw.get("ignoreIssues"));
        for Workspace { name, .. } in workspaces {
            add(name, self.for_workspace(name).get("ignoreIssues"));
        }
        found
    }

    /// How severe each type of issue is, such as `off`.
    pub fn rules(&self) -> Vec<(String, String)> {
        let rules = self.raw.get("rules").and_then(Value::as_object);
        let rules = rules.into_iter().flatten();
        rules
            .filter_map(|(kind, rule)| Some((kind.clone(), rule.as_str()?.to_string())))
            .collect()
    }

    pub fn workspace_keys(&self) -> impl Iterator<Item = &String> {
        let workspaces = self.raw.get("workspaces").and_then(Value::as_object);
        workspaces.into_iter().flatten().map(|(key, _)| key)
    }

    fn for_workspace(&self, name: &str) -> &Map<String, Value> {
        static NONE: LazyLock<Map<String, Value>> = LazyLock::new(Map::new);
        let workspaces = self.raw.get("workspaces").and_then(Value::as_object);
        let Some(workspaces) = workspaces else {
            return if name == "." { &self.raw } else { &NONE };
        };
        let key = self.key_for(name);
        let config = key.and_then(|key| workspaces[key].as_object());
        config.unwrap_or(&NONE)
    }

    fn key_for(&self, workspace: &str) -> Option<&String> {
        let mut keys: Vec<&String> = self.workspace_keys().collect();
        keys.reverse();
        // The deepest one applies, and the last one of those.
        keys.sort_by_key(|key| std::cmp::Reverse(key.split('/').count()));
        keys.into_iter().find(|key| match key.as_str() {
            "." => workspace == ".",
            key => Glob::new(key).matches(workspace),
        })
    }

    /// The key of the configuration of a workspace, unless that is its name. The root
    /// can also be configured without a key.
    fn config_key(&self, workspace: &str) -> Option<&str> {
        let key = self.key_for(workspace)?;
        (workspace == "." || key != workspace).then_some(key)
    }

    /// Also returns the names of all packages, with those to ignore.
    /// `reports_subpaths` is for workspaces that don't say so themselves.
    pub fn workspaces(
        &self,
        root: &str,
        manifest: Value,
        reports_subpaths: bool,
    ) -> (Vec<Workspace>, Vec<String>) {
        let listed = listed_workspaces(root, &manifest);
        let (excluded, mut patterns): (Vec<_>, Vec<_>) = listed
            .into_iter()
            .map(|pattern| pattern.replacen("./", "", 1))
            .partition(|pattern| pattern.starts_with('!'));
        let mut ignored: Vec<String> = excluded.iter().map(|name| name[1..].to_string()).collect();
        // A `!` at the end is only for production.
        let configured = self.list("ignoreWorkspaces").into_iter();
        ignored.extend(
            configured.filter_map(|pattern| match pattern.strip_suffix('!') {
                Some(pattern) => self.mode.is_production().then(|| pattern.to_string()),
                None => Some(pattern),
            }),
        );
        patterns.extend(self.workspace_keys().filter(|key| *key != ".").cloned());

        let mut found = BTreeMap::new();
        for pattern in &patterns {
            find_packages(root, pattern, &mut found);
        }
        found.insert(".".to_string(), manifest);
        let is_excluded = Globs::new(excluded.iter().map(|name| &name[1..]));
        let packages = found.keys().filter(|name| !is_excluded.matches(name));
        let packages = packages.cloned().collect();
        let is_ignored = Globs::new(&ignored);
        found.retain(|name, _| name == "." || !is_ignored.matches(name));

        let names: Vec<String> = found.keys().cloned().collect();
        let workspaces = found.into_iter().map(|(name, manifest)| {
            let config = self.for_workspace(&name);
            let is_below = |other: &str| {
                other != name && (name == "." || other.starts_with(&format!("{name}/")))
            };
            let mut negated: Vec<String> = ignored
                .iter()
                .filter(|pattern| is_below(pattern) && !pattern.starts_with('!'))
                .map(|pattern| format!("!{pattern}"))
                .collect();
            let below = names.iter().filter(|other| is_below(other));
            negated.extend(below.map(|name| format!("!{}", escape(name))));

            let settings = self.raw.clone().into_iter().chain(config.clone()).collect();
            let compilers = Compilers::new(&manifest, self.raw.get("compilers"), &settings);
            let extensions: Vec<&str> = compilers.extensions().map(|name| &name[1..]).collect();
            let extensions = extensions.join(",");
            let entry = list(config.get("entry"));
            Workspace {
                config_key: self.config_key(&name).map(String::from),
                dir: join(root, &name),
                manifest,
                has_own_entries: entry.as_ref().is_some_and(|entry| !entry.is_empty()),
                entry: entry.unwrap_or_else(|| {
                    ["", "src/"]
                        .map(|dir| format!("{dir}{{index,cli,main}}.{{{extensions}}}!"))
                        .to_vec()
                }),
                project: list(config.get("project"))
                    .unwrap_or_else(|| vec![format!("**/*.{{{extensions}}}!")]),
                settings,
                compilers,
                reports_subpaths: {
                    let key = "includeSubpathExports";
                    let value = config.get(key).or(self.raw.get(key));
                    value.and_then(Value::as_bool).unwrap_or(reports_subpaths)
                },
                paths: match config.get("paths") {
                    Some(Value::Object(paths)) => paths.clone(),
                    _ => Map::new(),
                },
                negated,
                is_included: !is_ignored.matches(&name),
                ignored: ignored
                    .iter()
                    .filter(|pattern| name == "." || is_below(pattern))
                    .cloned()
                    .collect(),
                name,
            }
        });
        (workspaces.collect(), packages)
    }
}

impl Workspace {
    pub fn entry_globs(&self, mode: Mode) -> Globs {
        match mode.is_production() {
            true => self.globs(self.production_entries()),
            false => self.globs(without_production_exclusions(&self.entry)),
        }
    }

    pub fn has_default_entries(&self) -> bool {
        self.entry.iter().all(|pattern| {
            let pattern = pattern.strip_prefix("src/").unwrap_or(pattern);
            pattern.starts_with("{index,cli,main}.{js,mjs,cjs,jsx,ts,tsx,mts,cts")
        })
    }

    /// `tools` has patterns of tools for the files of the project, and
    /// `configs` those for configuration files.
    pub fn project_globs(&self, mode: Mode, tools: &[String], configs: &[String]) -> Globs {
        if !mode.is_production() {
            let tools = tools.iter().filter(|_| !self.project.is_empty());
            return self.globs(without_production_exclusions(&self.project).chain(tools));
        }
        if self.project.is_empty() {
            return self.globs(self.production_entries());
        }
        let patterns = self.project.iter().filter_map(|pattern| {
            if pattern.starts_with('!') || pattern.ends_with('!') {
                return Some(pattern.clone());
            }
            // What is also there with a `!` is for both.
            let is_repeated = self.project.contains(&format!("{pattern}!"));
            (!is_repeated).then(|| format!("!{pattern}"))
        });
        let tools = tools.iter().chain(configs);
        let tools = tools.map(|pattern| format!("!{}", pattern.trim_start_matches('!')));
        self.globs(patterns.chain(self.development_entries()).chain(tools))
    }

    /// Whether the file is in a workspace that the configuration leaves out.
    pub fn is_in_ignored_workspace(&self, path: &str, root: &str) -> bool {
        if self.ignored.is_empty() {
            return false;
        }
        let (excepted, ignored): (Vec<&String>, Vec<&String>) =
            (self.ignored.iter()).partition(|pattern| pattern.starts_with('!'));
        let ignored = Globs::new(ignored);
        let excepted = Globs::new(excepted.iter().map(|pattern| &pattern[1..]));
        let file = super::path::relative(root, path).unwrap_or(path);
        let mut dirs = file.match_indices('/').map(|(end, _)| &file[..end]);
        !dirs.clone().any(|dir| excepted.matches(dir)) && dirs.any(|dir| ignored.matches(dir))
    }

    fn production_entries(&self) -> Vec<String> {
        let entries = self.entry.iter().filter(|pattern| pattern.ends_with('!'));
        let entries: Vec<String> = entries.cloned().collect();
        match entries.is_empty() {
            true => entries,
            false => entries
                .into_iter()
                .chain(self.development_entries())
                .collect(),
        }
    }

    /// Patterns that exclude the entry files that are only for development.
    fn development_entries(&self) -> impl Iterator<Item = String> + '_ {
        let entries = self.entry.iter().filter(|pattern| {
            !pattern.ends_with('!') && !self.entry.contains(&format!("{pattern}!"))
        });
        entries.map(|pattern| format!("!{}", pattern.trim_start_matches('!')))
    }

    /// The name of the package. Without one, it's called like its directory, unless
    /// it needs a package of that name, like `examples/express`.
    pub fn package_name(&self) -> String {
        let name = self.manifest.get("name").and_then(Value::as_str);
        if let Some(name) = name.filter(|name| !name.is_empty()) {
            return name.to_string();
        }
        let mut parts = self.dir.rsplit('/');
        let base = parts.next().unwrap_or_default();
        let name = match parts.next() {
            Some(scope) if scope.starts_with('@') => format!("{scope}/{base}"),
            _ => base.to_string(),
        };
        let mut lists = ["dependencies", "devDependencies", "peerDependencies"].iter();
        let is_other = lists.any(|list| {
            let list = self.manifest.get(list);
            list.is_some_and(|list| list.get(&name).is_some())
        });
        if is_other {
            String::new()
        } else {
            name
        }
    }

    pub fn setting(&self, key: &str) -> Option<&Value> {
        self.settings.get(key)
    }

    /// Makes the patterns relative to the root of the project.
    pub fn globs<S: AsRef<str>>(&self, patterns: impl IntoIterator<Item = S>) -> Globs {
        let patterns = patterns.into_iter();
        let patterns = patterns.map(|pattern| in_dir(&self.name, pattern.as_ref()));
        Globs::new(patterns.chain(self.negated.iter().cloned()))
    }
}

/// Excluding a pattern with a `!` at the end is only for production.
fn without_production_exclusions(patterns: &[String]) -> impl Iterator<Item = &String> {
    let mut patterns = patterns.iter();
    std::iter::from_fn(move || {
        patterns.find(|pattern| !(pattern.starts_with('!') && pattern.ends_with('!')))
    })
}

/// The pattern with the directory in front, after its `!`.
fn in_dir(dir: &str, pattern: &str) -> String {
    let (mark, pattern) = match pattern.strip_prefix('!') {
        Some(pattern) if !pattern.starts_with('(') => ("!", pattern),
        _ => ("", pattern),
    };
    format!("{mark}{}", join(&escape(dir), pattern))
}

/// The strings of a list, or a single one.
fn list(value: Option<&Value>) -> Option<Vec<String>> {
    match value? {
        Value::String(item) => Some(vec![item.clone()]),
        Value::Array(items) => {
            let items = items.iter().filter_map(Value::as_str);
            Some(items.map(String::from).collect())
        }
        _ => None,
    }
}

fn listed_workspaces(root: &str, manifest: &Value) -> Vec<String> {
    let source = fs::read_to_string(join(root, "pnpm-workspace.yaml")).ok();
    let pnpm = source.and_then(|source| value::parse_yaml(&source));
    let packages = pnpm.as_ref().and_then(|pnpm| list(pnpm.get("packages")));
    let workspaces = manifest.get("workspaces");
    packages
        .or_else(|| list(workspaces))
        .or_else(|| list(workspaces?.get("packages")))
        .unwrap_or_default()
}

/// Finds the packages that a pattern such as `packages/*` stands for.
fn find_packages(root: &str, pattern: &str, found: &mut BTreeMap<String, Value>) {
    let mut add = |name: &str| {
        let dir = join(root, name);
        if let Ok(manifest) = read_json(&Path::new(&dir).join("package.json")) {
            found.insert(name.to_string(), manifest);
        }
    };
    let pattern = join("", pattern);
    if pattern.is_empty() {
        // The root is always one.
        return;
    }
    if !is_glob(&pattern) {
        return add(&pattern);
    }
    let start = pattern.split('/').take_while(|part| !is_glob(part));
    let start = start.collect::<Vec<_>>().join("/");
    let glob = Glob::new(&pattern);
    let walk = ignore::WalkBuilder::new(join(root, &start))
        .standard_filters(false)
        .max_depth((!pattern.contains("**")).then(|| pattern.split('/').count()))
        .filter_entry(|entry| entry.file_name() != "node_modules")
        .build();
    for entry in walk.flatten() {
        if entry.file_name() == "package.json" {
            let path = to_text(entry.path());
            let name = super::path::relative(root, dirname(&path)).unwrap_or_default();
            if glob.matches(name) {
                add(name);
            }
        }
    }
}
