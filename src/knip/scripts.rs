//! Reads the `scripts` of `package.json`.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use crate::value;

use super::{
    commands::{self, Context, Input, Kind},
    config::{Config, Workspace},
    gitignore,
    glob::is_glob,
    issues::Issue,
    lines::Position,
    packages::{Ignored, Packages, Reference},
    path::{dirname, is_in_node_modules, join, relative},
    resolve::{installed_name, is_package, package_of, Resolver},
    typescript,
};

/// The files that `node --test` runs.
const TESTS: [&str; 4] = [
    "**/*{.,-,_}test.{cjs,mjs,js,cts,mts,ts}",
    "**/test-*.{cjs,mjs,js,cts,mts,ts}",
    "**/test.{cjs,mjs,js,cts,mts,ts}",
    "**/test/**/*.{cjs,mjs,js,cts,mts,ts}",
];

/// What the scripts of all workspaces use, besides installed packages.
#[derive(Default)]
pub struct Found {
    pub entries: Vec<String>,
    /// Files that are only for development. In production they are no entries.
    pub development: HashSet<String>,
    pub issues: Vec<Issue>,
    /// The catalogs and packages in commands such as `pnpm dlx package@catalog:`.
    pub catalogs: Vec<(String, String)>,
}

/// The only script that is for production.
const START: &str = "start";

/// Names that `package.json` can have for notes start with something else.
fn scripts_of(manifest: &Value) -> impl Iterator<Item = (&String, &str)> {
    let scripts = manifest.get("scripts").and_then(Value::as_object);
    let scripts = scripts.into_iter().flatten();
    let is_word = |char: char| char.is_ascii_alphanumeric() || char == '_';
    let scripts = scripts.filter(move |(name, _)| name.starts_with(is_word));
    scripts.filter_map(|(name, script)| Some((name, script.as_str()?)))
}

pub fn read(
    root: &str,
    config: &Config,
    workspaces: &[Workspace],
    files: &[String],
    resolver: &Resolver,
    packages: &mut Packages,
) -> Found {
    let has_tests = |workspace: &Workspace| {
        let mut scripts = scripts_of(&workspace.manifest);
        scripts.any(|(_, script)| commands::runs_node_tests(script))
    };
    let root_workspace = workspaces.iter().find(|workspace| workspace.name == ".");
    let root_has_tests = root_workspace.is_some_and(has_tests);

    let mut found = Found::default();
    let ignored = ["ignoreDependencies", "ignoreBinaries", "ignoreUnresolved"]
        .map(|key| Ignored::new(config, workspaces, key));
    // The configurations of TypeScript that the root has for others.
    let mut shared: HashMap<usize, Vec<String>> = HashMap::new();
    let with_typescript: Vec<bool> = workspaces
        .iter()
        .map(|workspace| workspace.is_included && typescript::is_enabled(workspace) == Some(true))
        .collect();
    for (index, workspace) in workspaces.iter().enumerate() {
        let is_production = config.mode.is_production();
        let patterns = vec!["server.js".to_string()];
        let mut development = Vec::new();
        if root_has_tests || has_tests(workspace) {
            development.extend(TESTS.map(String::from));
        }
        let file = join(&workspace.dir, "package.json");
        let owner = |dir: &str| packages.owner(dir);
        let manifests = |dir: &str| Some(&workspaces[owner(dir)?].manifest);
        let context = Context::new(root, &workspace.dir, &file, &workspace.manifest, &manifests);
        let find = |is_start: bool| {
            let scripts = scripts_of(&workspace.manifest);
            let scripts = scripts.filter(move |(name, _)| (*name == START) == is_start);
            commands::find(scripts.map(|(_, script)| script), &context)
        };
        let started = find(true).into_iter().map(|input| Input {
            is_production: true,
            ..input
        });
        let inputs: Vec<Input> = find(false).into_iter().chain(started).collect();
        if !workspace.is_included {
            let catalogs = inputs.into_iter().filter_map(|input| match input.kind {
                Kind::Catalog(catalog) => Some((catalog, input.name)),
                _ => None,
            });
            found.catalogs.extend(catalogs);
            continue;
        }
        let mut reader = Reader {
            root,
            file: file.clone(),
            workspace,
            index,
            workspaces,
            resolver,
            packages,
            ignored: &ignored,
            is_production,
            patterns,
            development,
            found: &mut found,
            seen: HashSet::new(),
            configs: Vec::new(),
        };
        for input in inputs {
            reader.handle(&input);
        }
        if typescript::is_enabled(workspace).is_some() {
            let around = reader.packages.around(index);
            if around.iter().any(|index| with_typescript[*index]) {
                reader.configs.extend(typescript::configs(workspace));
            }
            reader
                .configs
                .extend(shared.remove(&index).unwrap_or_default());
            reader.read_configs(&mut shared);
        }
        let Reader {
            mut patterns,
            development,
            ..
        } = reader;
        if is_production {
            let globs = workspace.globs(&development);
            let files = files.iter().filter(|file| globs.matches(file));
            found.development.extend(files.map(|file| join(root, file)));
        } else {
            patterns.extend(development);
        }
        let globs = workspace.globs(&patterns);
        let entries = files.iter().filter(|file| globs.matches(file));
        found.entries.extend(entries.map(|file| join(root, file)));
    }
    found
}

struct Reader<'r, 'w> {
    root: &'r str,
    /// The file that uses something, such as `package.json`.
    file: String,
    workspace: &'r Workspace,
    index: usize,
    workspaces: &'r [Workspace],
    resolver: &'r Resolver,
    packages: &'r mut Packages<'w>,
    ignored: &'r [Ignored; 3],
    is_production: bool,
    /// Patterns for entry files.
    patterns: Vec<String>,
    /// Those that are only for development.
    development: Vec<String>,
    found: &'r mut Found,
    seen: HashSet<(&'static str, String)>,
    /// Configurations of TypeScript to read.
    configs: Vec<String>,
}

impl Reader<'_, '_> {
    /// Reads configurations of TypeScript, with the ones they lead to.
    fn read_configs(&mut self, shared: &mut HashMap<usize, Vec<String>>) {
        let mut seen = HashSet::new();
        while let Some(path) = self.configs.pop() {
            let Some(owner) = self.packages.owner(&path) else {
                continue;
            };
            if self.workspace.name == "." && owner != self.index {
                shared.entry(owner).or_default().push(path);
                continue;
            }
            if !seen.insert(path.clone()) {
                continue;
            }
            let source = std::fs::read_to_string(&path).unwrap_or_default();
            let Some(config) = value::parse_json(&source) else {
                continue;
            };
            let inputs = typescript::find(&config, &path, &self.workspace.dir);
            self.file = path;
            self.seen.clear();
            for input in inputs {
                self.handle(&input);
            }
        }
    }

    /// Where something is used.
    fn dir_of<'d>(&'d self, input: &'d Input) -> &'d str {
        input.dir.as_deref().unwrap_or(dirname(&self.file))
    }

    fn handle(&mut self, input: &Input) {
        let owner = self.packages.owner(self.dir_of(input));
        let index = owner.unwrap_or(self.index);
        let name = &input.name;
        match &input.kind {
            Kind::Binary => {
                let is_global = || {
                    let setting = self.workspaces[index].setting("ignoreGlobalBinaries");
                    setting.and_then(Value::as_bool) != Some(false)
                        && commands::GLOBAL_BINARIES.contains(&name.as_str())
                };
                if !self
                    .packages
                    .credit_binary(index, name, !input.is_production)
                    && self.is_reportable(input)
                    && !is_global()
                {
                    self.report("binaries", index, name);
                }
            }
            Kind::Package => match package_of(name) {
                Some(package) => self.credit(input, index, package),
                None => self.file(input, index),
            },
            Kind::Module | Kind::Config(_) => self.package_or_file(input, index),
            Kind::File if is_in_node_modules(name) => self.package_or_file(input, index),
            Kind::File => self.file(input, index),
            Kind::Glob if self.is_production && !input.is_production && !is_glob(name) => {
                let input = Input {
                    kind: Kind::File,
                    ..input.clone()
                };
                self.file(&input, index);
            }
            Kind::Glob => {
                let dir = input.dir.as_ref().unwrap_or(&self.workspace.dir);
                let pattern = name.trim_start_matches('!');
                let mark = &name[..name.len() - pattern.len()];
                let pattern = join(dir, pattern);
                let pattern = relative(&self.workspace.dir, &pattern).unwrap_or(&pattern);
                let patterns = match input.is_production {
                    true => &mut self.patterns,
                    false => &mut self.development,
                };
                patterns.push(format!("{mark}{pattern}"));
            }
            Kind::Catalog(catalog) => self.found.catalogs.push((catalog.clone(), name.clone())),
        }
    }

    fn report(&mut self, kind: &'static str, workspace: usize, name: &str) {
        let [dependencies, binaries, unresolved] = self.ignored;
        let is_ignored = match kind {
            "binaries" => binaries.has(workspace, name),
            "unlisted" => dependencies.has_package(workspace, name),
            _ => unresolved.has(workspace, name) || dependencies.has(workspace, name),
        };
        if !is_ignored && self.seen.insert((kind, name.to_string())) {
            self.found.issues.push(Issue {
                kind,
                file: relative(self.root, &self.file)
                    .unwrap_or(&self.file)
                    .to_string(),
                symbol: name.to_string(),
                parent: None,
                symbol_kind: "unknown",
                position: Position::default(),
                symbols: Vec::new(),
            });
        }
    }

    fn is_reportable(&self, input: &Input) -> bool {
        !input.is_optional && (input.is_production || !self.is_production)
    }

    fn add_entry(&mut self, input: &Input, path: String) {
        if input.kind == Kind::Config("typescript") {
            return self.configs.push(path);
        }
        if input.is_production || !self.is_production {
            self.found.entries.push(path);
        } else if !input.is_optional {
            self.found.development.insert(path);
        }
    }

    fn is_listed(&mut self, input: &Input, index: usize, name: &str) -> bool {
        let reference = Reference {
            name,
            is_type_only: input.is_type_only || matches!(input.kind, Kind::Config(_)),
            is_installed: true,
            is_published: false,
            is_development: !input.is_production,
            is_caught: false,
        };
        let is_listed = self.packages.credit(index, reference);
        let owner = self.packages.owner(&self.file);
        let owner = owner.filter(|owner| input.credits_owner && *owner != index);
        owner.is_some_and(|owner| self.packages.credit(owner, reference)) || is_listed
    }

    fn credit(&mut self, input: &Input, index: usize, name: &str) {
        if !self.is_listed(input, index, name) && self.is_reportable(input) {
            self.report("unlisted", index, name);
        }
    }

    fn package_or_file(&mut self, input: &Input, index: usize) {
        let dir = self.dir_of(input);
        let is_file = || std::path::Path::new(&join(dir, &input.name)).is_file();
        let installed;
        let name = match is_in_node_modules(&input.name) {
            true => {
                installed = installed_name(&input.name);
                Some(installed.as_str())
            }
            false => package_of(&input.name),
        };
        let name = name.filter(|_| !matches!(input.kind, Kind::Config(_)) || !is_file());
        let Some(name) = name else {
            return self.file(input, index);
        };
        let is_workspace = self.packages.is_workspace(name);
        let is_installed = is_workspace || self.packages.is_installed(name, dir);
        if self.is_listed(input, index, name) {
            // A workspace can have a file that is only used like this.
            let path = self.resolver.locate(&input.name, &self.file);
            let path = path.filter(|path| is_workspace && !is_in_node_modules(path));
            if let Some(path) = path {
                self.add_entry(input, path);
            }
        } else if !is_installed {
            self.file(input, index);
        } else if self.is_reportable(input) {
            self.report("unlisted", index, name);
        }
    }

    fn file(&mut self, input: &Input, index: usize) {
        let name = &input.name;
        let dir = self.dir_of(input);
        let near = join(dir, "file.ts");
        let path = match name.starts_with(['#', '~', '@', '/']) {
            true => name.clone(),
            false => join(dir, name),
        };
        let located = self.resolver.locate(&path, &near);
        let mut located = located.or_else(|| self.resolver.locate(name, &near));
        if input.kind == Kind::File {
            let source = self.resolver.source_of(located.as_ref().unwrap_or(&path));
            located = source.or(located);
        }
        match located {
            Some(path) if !is_in_node_modules(&path) => {
                if !gitignore::is_ignored(&path) {
                    self.add_entry(input, path);
                }
            }
            Some(path) => {
                let package = installed_name(&path);
                if is_package(&package) {
                    self.credit(input, index, &package);
                }
            }
            None if !path.starts_with('/') => {
                if let Some(package) = package_of(name) {
                    self.credit(input, index, package);
                }
            }
            None => {
                let is_quiet = matches!(input.kind, Kind::File | Kind::Config(_));
                if !is_quiet && self.is_reportable(input) && !gitignore::is_ignored(&path) {
                    self.report("unresolved", index, name);
                }
            }
        }
    }
}
