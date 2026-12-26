//! Runs the tools of each workspace, and what the scripts of `package.json`
//! use along with them.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use rayon::iter::{
    IndexedParallelIterator, IntoParallelIterator, IntoParallelRefIterator, ParallelIterator,
};
use serde_json::Value;

use super::{read, table::TOOLS, to_owned, ConfigFile, Overrides, Project, Tool};
use crate::project::{
    glob::{escape, is_glob, Globs},
    ignores::Ignores,
    inputs::{Handler, Input, Kind},
    issues::Issue,
    packages::Packages,
    path::{extension, join, relative},
    resolve::Resolver,
};

/// The only script that is for production.
const START: &str = "start";

/// What scripts and tools use, besides installed packages.
#[derive(Default)]
pub struct Found {
    pub entries: HashSet<String>,
    /// In production, files that match patterns for development. They aren't
    /// entries.
    pub development: HashSet<String>,
    /// In production, other files that something for development uses.
    pub referenced: HashSet<String>,
    pub issues: Vec<Issue>,
    /// What inputs name, and the file that is for resolving it.
    pub specifiers: Vec<(String, String)>,
    /// The catalogs and packages in commands such as `pnpm dlx package@catalog:`.
    pub catalogs: Vec<(String, String)>,
    /// For the workspace at a directory, a name and the paths it stands for.
    pub aliases: Vec<(String, String, Vec<String>)>,
}

/// An input with where it comes from.
#[derive(Clone)]
struct Item {
    input: Input,
    file: String,
    /// It's a pattern of the tool or the configuration.
    is_listed: bool,
    /// Patterns that exclude files are only for the ones of the same tool.
    group: Option<&'static str>,
}

/// A configuration file of a tool in a workspace.
type ConfigKey = (usize, &'static str, String);

struct Runner<'r, 'w, 'c> {
    projects: &'r [Project<'r>],
    handler: Handler<'r, 'w>,
    ignores: &'r mut Ignores<'c>,
    /// Configuration files that something else names.
    pending: Vec<ConfigKey>,
    seen: HashSet<ConfigKey>,
    /// What the configuration files in the usual places use.
    resolved: HashMap<ConfigKey, Option<Vec<Input>>>,
    /// Patterns of the root for files of other workspaces.
    handed: HashMap<usize, Vec<Item>>,
    found: Found,
}

pub fn run(
    projects: &[Project],
    resolver: &Resolver,
    packages: &mut Packages,
    ignores: &mut Ignores,
) -> Found {
    let Some(first) = projects.first() else {
        return Found::default();
    };
    let handler = Handler::new(
        first.root,
        first.workspaces,
        resolver,
        packages,
        first.is_production,
    );
    let mut runner = Runner {
        projects,
        handler,
        ignores,
        pending: Vec::new(),
        seen: HashSet::new(),
        resolved: resolve_all(projects),
        handed: HashMap::new(),
        found: Found::default(),
    };
    for index in 0..projects.len() {
        let mut items = runner.handed.remove(&index).unwrap_or_default();
        items.extend(runner.run_workspace(index));
        runner.add_all(index, items);
    }
    let mut found = runner.found;
    found.specifiers = std::mem::take(&mut runner.handler.specifiers);
    found.issues = runner.handler.take_issues(runner.ignores);
    found
}

/// Reading the files takes most of the time, so this does it ahead of the rest.
fn resolve_all(projects: &[Project]) -> HashMap<ConfigKey, Option<Vec<Input>>> {
    let tools = projects.par_iter().enumerate();
    let tools = tools.flat_map_iter(|(index, project)| {
        let tools = project.tools.iter();
        tools.map(move |tool| (index, *tool))
    });
    let files = tools.flat_map(|(index, tool)| {
        let project = &projects[index];
        let files = project.config_files(&config_patterns(project, tool));
        files.into_par_iter().map(move |path| {
            let inputs = read_file(project, tool, &path, false);
            ((index, tool.name, path), inputs)
        })
    });
    files.collect()
}

fn read_file(project: &Project, tool: &Tool, path: &str, is_nested: bool) -> Option<Vec<Input>> {
    let file = ConfigFile {
        project,
        path,
        key: tool.key.unwrap_or(tool.name),
        is_nested,
    };
    read::read(tool.name, &file)
}

fn config_patterns(project: &Project, tool: &Tool) -> Vec<String> {
    let overrides = Overrides::new(project.workspace, tool);
    overrides.config.unwrap_or_else(|| to_owned(tool.config))
}

/// Names that `package.json` can have for notes start with something else.
fn scripts_of(manifest: &Value) -> impl Iterator<Item = (&String, &str)> {
    let scripts = manifest.get("scripts").and_then(Value::as_object);
    let scripts = scripts.into_iter().flatten();
    let is_word = |char: char| char.is_ascii_alphanumeric() || char == '_';
    let scripts = scripts.filter(move |(name, _)| name.starts_with(is_word));
    scripts.filter_map(|(name, script)| Some((name, script.as_str()?)))
}

fn manifest_path(project: &Project) -> String {
    join(project.dir, "package.json")
}

impl Runner<'_, '_, '_> {
    fn run_workspace(&mut self, index: usize) -> Vec<Item> {
        let project = &self.projects[index];
        let manifest = manifest_path(project);
        let mut items = Vec::new();
        for is_start in [false, true] {
            let scripts = scripts_of(project.manifest);
            let scripts = scripts.filter(|(name, _)| (*name == START) == is_start);
            let scripts = scripts.map(|(_, script)| script);
            for mut input in project.commands(scripts, &manifest) {
                input.is_production |= is_start;
                self.add_input(index, input, &manifest, &mut items);
            }
        }
        for tool in &project.tools {
            let mut files = project.config_files(&config_patterns(project, tool));
            files.extend(self.take_pending(index, tool.name));
            items.extend(self.run_tool(index, tool, &files, false));
        }
        // Those that configuration files name.
        while let Some(next) = self.pending.iter().find(|pending| pending.0 == index) {
            let name = next.1;
            let files = self.take_pending(index, name);
            let is_disabled =
                project.workspace.setting(name).and_then(Value::as_bool) == Some(false);
            match TOOLS.iter().find(|tool| tool.name == name) {
                Some(tool) if !is_disabled => {
                    let key = |path: &String| (index, tool.name, path.clone());
                    let mut files = files;
                    files.retain(|path| !self.seen.contains(&key(path)));
                    if !files.is_empty() {
                        items.extend(self.run_tool(index, tool, &files, true));
                    }
                }
                _ => items.extend(files.into_iter().map(|path| Item {
                    input: Input::entry(path),
                    file: manifest.clone(),
                    is_listed: false,
                    group: None,
                })),
            }
        }
        items
    }

    fn take_pending(&mut self, index: usize, name: &str) -> Vec<String> {
        let pending = std::mem::take(&mut self.pending).into_iter();
        let (taken, rest) = pending.partition(|(at, tool, _)| *at == index && *tool == name);
        self.pending = rest;
        let taken: Vec<ConfigKey> = taken;
        taken.into_iter().map(|(_, _, path)| path).collect()
    }

    /// Configuration files wait for their tool, and the rest goes to `items`.
    fn add_input(&mut self, index: usize, input: Input, file: &str, items: &mut Vec<Item>) {
        let Kind::Config(tool) = input.kind else {
            items.push(Item {
                input: self.to_file(input),
                file: file.to_string(),
                is_listed: false,
                group: None,
            });
            return;
        };
        let Some(path) = self.handler.handle(&input, file, index) else {
            return;
        };
        let project = &self.projects[index];
        // The root can name a file of another workspace.
        let owner = self.handler.packages.owner(&path);
        let owner = owner.filter(|_| project.dir == project.root);
        let key = (owner.unwrap_or(index), tool, path);
        if !self.seen.contains(&key) && !self.pending.contains(&key) {
            self.pending.push(key);
        }
    }

    /// In production a single file that a script starts for development isn't a
    /// pattern, which would exclude the file.
    fn to_file(&self, input: Input) -> Input {
        let is_development = self.handler.is_production && !input.is_production;
        let is_file = input.kind == Kind::Glob && !is_glob(&input.name);
        match is_development && is_file && !input.name.starts_with('!') {
            true => Input {
                kind: Kind::File,
                ..input
            },
            false => input,
        }
    }

    fn run_tool(
        &mut self,
        index: usize,
        tool: &'static Tool,
        files: &[String],
        is_nested: bool,
    ) -> Vec<Item> {
        let project = &self.projects[index];
        let manifest = manifest_path(project);
        let overrides = Overrides::new(project.workspace, tool);
        let to_item = |input, is_listed| Item {
            input,
            file: manifest.clone(),
            is_listed,
            group: None,
        };

        let mut items = Vec::new();
        // The configuration says it better than what is usual.
        let mut is_configured = false;
        for path in files {
            let key = (index, tool.name, path.clone());
            let is_new = self.seen.insert(key.clone());
            let inputs = self.resolved.remove(&key);
            let inputs = inputs.unwrap_or_else(|| read_file(project, tool, path, is_nested));
            is_configured |= inputs.is_some() && *path != manifest;
            if !is_new {
                continue;
            }
            for input in inputs.into_iter().flatten() {
                self.add_input(index, input, path, &mut items);
            }
            if *path != manifest && !extension(path).is_empty() {
                // The name of a directory can have brackets.
                let own = relative(project.dir, path).filter(|own| is_glob(own));
                let pattern = own.map_or_else(|| path.clone(), escape);
                items.push(to_item(Input::entry(pattern), false));
            }
        }
        if let Some(entry) = overrides.entry {
            for pattern in entry {
                let mut input = Input::entry(pattern);
                input.is_production = project.is_production && !tool.production.is_empty();
                items.push(to_item(input, true));
            }
        } else if !is_configured {
            let entry = tool.entry.iter().map(|pattern| Input::entry(*pattern));
            let production = tool.production.iter();
            let production = production.map(|pattern| Input::entry(*pattern).production());
            items.extend(entry.chain(production).map(|input| to_item(input, true)));
        }
        for input in read::defaults(tool.name, project) {
            self.add_input(index, input, &manifest, &mut items);
        }

        if items.iter().any(|item| item.input.name.starts_with('!')) {
            for item in &mut items {
                let key = (index, tool.name, item.input.name.clone());
                item.group = (!self.seen.contains(&key)).then_some(tool.name);
            }
        }
        items
    }

    fn add_all(&mut self, index: usize, items: Vec<Item>) {
        let project = &self.projects[index];
        let is_production = self.handler.is_production;
        let mut groups = Groups::default();
        for item in items {
            let Item { input, file, .. } = &item;
            let is_active = input.is_production || !is_production;
            if item.is_listed && is_active && !is_glob(&input.name) {
                // A listed file is an entry file even if Git ignores it.
                let path = join(project.dir, input.name.trim_end_matches('!'));
                if Path::new(&path).is_file() && self.handler.resolver.git.is_ignored(&path) {
                    self.found.entries.insert(path);
                    continue;
                }
            }
            match &input.kind {
                Kind::Glob => {
                    groups.add(project, &item);
                    self.hand_over(index, &item);
                }
                Kind::Catalog(catalog) => {
                    let used = (catalog.clone(), input.name.clone());
                    self.found.catalogs.push(used);
                }
                Kind::Alias(targets) => {
                    let base = input.dir.as_deref().unwrap_or(project.dir);
                    let targets = targets.iter().map(|target| join(base, target));
                    let alias = (
                        project.dir.to_string(),
                        input.name.clone(),
                        targets.collect(),
                    );
                    self.found.aliases.push(alias);
                }
                Kind::Ignore(setting) => self.ignores.add(setting, index, &input.name),
                kind => {
                    let is_file = *kind == Kind::File;
                    let path = self.handler.handle(input, file, index);
                    let path = path.filter(|path| {
                        !is_file
                            || !project
                                .workspace
                                .is_in_ignored_workspace(path, project.root)
                    });
                    match path {
                        Some(path) if is_active => drop(self.found.entries.insert(path)),
                        Some(path) if !input.is_optional => {
                            self.found.referenced.insert(path);
                        }
                        _ => {}
                    }
                }
            }
        }
        let is_development = groups.globs(project, |group| &group.development);
        let is_entry = groups.globs(project, |group| &group.production);
        let find = |globs: &[Globs]| -> HashSet<&String> {
            globs
                .iter()
                .flat_map(|globs| globs.find(project.files))
                .collect()
        };
        let to_path = |file: &&String| join(project.root, file);
        let entries = find(&is_entry);
        let development = find(&is_development);
        self.found.entries.extend(entries.iter().map(to_path));
        match is_production {
            true => {
                let development = development.difference(&entries).map(to_path);
                self.found.development.extend(development);
            }
            false => self.found.entries.extend(development.iter().map(to_path)),
        }
    }

    /// In production, a pattern of the root for development only excludes files
    /// of the workspace that they are in.
    fn hand_over(&mut self, index: usize, item: &Item) {
        let project = &self.projects[index];
        let name = &item.input.name;
        let has_dir = item
            .input
            .dir
            .as_ref()
            .is_some_and(|dir| dir != project.dir);
        let is_own = has_dir || item.group.is_some() || name.starts_with('!');
        if project.dir != project.root || is_own {
            return;
        }
        let path = join(project.dir, name);
        let owner = self.handler.packages.owner(&path);
        if let Some(owner) = owner.filter(|owner| *owner != index) {
            let mut item = item.clone();
            item.input.name = path;
            item.input.dir = None;
            self.handed.entry(owner).or_default().push(item);
        }
    }
}

/// Patterns that share the ones that exclude files.
#[derive(Default)]
struct Group {
    /// Leaves out other workspaces.
    is_scoped: bool,
    production: Vec<String>,
    development: Vec<String>,
}

/// The tool, the directory that the patterns are relative to, and whether they
/// can match files of other workspaces.
type GroupKey = (Option<&'static str>, Option<String>, bool);

#[derive(Default)]
struct Groups(HashMap<GroupKey, Group>);

impl Groups {
    fn add(&mut self, project: &Project, item: &Item) {
        let Item {
            input, file, group, ..
        } = item;
        let (mark, name) = match input.name.strip_prefix('!') {
            Some(name) if !name.starts_with('(') => ("!", name),
            _ => ("", input.name.as_str()),
        };
        let base = input.dir.as_ref().filter(|dir| *dir != project.dir);
        let is_from_config = *file != manifest_path(project);
        let is_scoped = base.is_none() && !is_from_config && input.name.starts_with("**/");
        let is_unscoped = group.is_none() && base.is_none() && !is_scoped;
        let key = (
            *group,
            base.cloned(),
            is_unscoped && !project.workspace.negated.is_empty(),
        );
        let path = match crate::path::is_absolute(name) {
            true => relative(project.root, &join("", name)).map(String::from),
            false => {
                let dir = base.map_or(project.dir, String::as_str);
                let dir = relative(project.root, dir).map(crate::project::glob::escape);
                dir.map(|dir| join(&dir, name))
            }
        };
        // Files outside of the project aren't a part of it.
        let Some(path) = path.filter(|path| !path.starts_with("..")) else {
            return;
        };
        let group = self.0.entry(key).or_default();
        group.is_scoped |= is_scoped;
        let patterns = match input.is_production {
            true => &mut group.production,
            false => &mut group.development,
        };
        patterns.push(format!("{mark}{path}"));
    }

    fn globs(&self, project: &Project, patterns: fn(&Group) -> &Vec<String>) -> Vec<Globs> {
        let globs = self.0.values().filter_map(|group| {
            let own = patterns(group);
            if own.iter().all(|pattern| pattern.starts_with('!')) {
                return None;
            }
            let all = match project.is_production {
                true => Vec::new(),
                // Both kinds are together, so each excludes files of the other.
                false => [&group.production, &group.development]
                    .into_iter()
                    .flatten()
                    .filter(|pattern| pattern.starts_with('!'))
                    .cloned()
                    .collect(),
            };
            let negated = project.workspace.negated.iter().filter(|_| group.is_scoped);
            let ignored = project.workspace.ignored.iter();
            let ignored = ignored.map(|pattern| format!("!{}", pattern.trim_start_matches('!')));
            let patterns = own.iter().cloned().chain(all).chain(negated.cloned());
            Some(Globs::new(patterns.chain(ignored)))
        });
        globs.collect()
    }
}
