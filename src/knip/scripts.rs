//! Reads the `scripts` of `package.json`.

use std::{cell::OnceCell, collections::HashSet};

use serde_json::Value;

use super::{
    commands::{self, Context, Input, Kind},
    config::{Config, Workspace},
    gitignore,
    glob::{escape, is_glob, Globs},
    issues::Issue,
    lines::Position,
    packages::{Ignored, Packages, Reference},
    path::{dirname, is_in_node_modules, join, relative},
    resolve::{installed_name, is_package, package_of, Resolver},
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

/// The packages, programs and imports that the configuration leaves out.
fn ignored_names(config: &Config, workspaces: &[Workspace]) -> [Ignored; 3] {
    ["ignoreDependencies", "ignoreBinaries", "ignoreUnresolved"]
        .map(|key| Ignored::new(config, workspaces, key))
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
    let ignored = ignored_names(config, workspaces);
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
        let mut reader = Reader {
            file: &file,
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
            shown: relative(root, &file).unwrap_or(&file),
        };
        for input in inputs {
            reader.handle(&input);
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

/// Reads the commands in code. They run in the directory of the file.
pub struct CodeReader<'r> {
    root: &'r str,
    workspaces: &'r [Workspace],
    files: &'r [String],
    resolver: &'r Resolver,
    config: &'r Config,
    /// Most projects don't need it.
    ignored: OnceCell<[Ignored; 3]>,
}

impl<'r> CodeReader<'r> {
    pub fn new(
        root: &'r str,
        config: &'r Config,
        workspaces: &'r [Workspace],
        files: &'r [String],
        resolver: &'r Resolver,
    ) -> Self {
        Self {
            root,
            workspaces,
            files,
            resolver,
            config,
            ignored: OnceCell::new(),
        }
    }

    pub fn read(&self, file: &str, scripts: &[&str], packages: &mut Packages, found: &mut Found) {
        let Some(index) = packages.owner(file) else {
            return;
        };
        let workspace = &self.workspaces[index];
        let is_production = self.config.mode.is_production();
        let dir = dirname(file);
        let owner = |dir: &str| packages.owner(dir);
        let manifests = |dir: &str| Some(&self.workspaces[owner(dir)?].manifest);
        let mut context = Context::new(self.root, dir, file, &workspace.manifest, &manifests);
        context.manifest_dir = Some(workspace.dir.clone());
        let inputs = commands::find(scripts, &context);
        let mut reader = Reader {
            file,
            workspace,
            index,
            workspaces: self.workspaces,
            resolver: self.resolver,
            packages,
            ignored: self
                .ignored
                .get_or_init(|| ignored_names(self.config, self.workspaces)),
            is_production,
            patterns: Vec::new(),
            development: Vec::new(),
            found,
            seen: HashSet::new(),
            shown: relative(self.root, file).unwrap_or(file),
        };
        for input in inputs {
            let dir = input.dir.unwrap_or_else(|| dir.to_string());
            if input.kind == Kind::Glob && is_glob(&input.name) {
                let pattern = join(&escape(&dir), &input.name);
                let globs = Globs::new(relative(&escape(self.root), &pattern));
                let files = self.files.iter().filter(|file| globs.matches(file));
                let files = files.map(|file| join(self.root, file));
                reader.found.entries.extend(files);
                continue;
            }
            let index = reader.packages.owner(&dir).unwrap_or(index);
            let input = Input {
                dir: Some(dir),
                is_production: input.is_production || is_production,
                ..input
            };
            match input.kind {
                Kind::Glob => reader.file(&input, index),
                _ => reader.handle(&input),
            }
        }
    }
}

struct Reader<'r, 'w> {
    /// The file with the scripts, and its name in the report.
    file: &'r str,
    shown: &'r str,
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
}

impl Reader<'_, '_> {
    fn handle(&mut self, input: &Input) {
        let owner = input.dir.as_ref().and_then(|dir| self.packages.owner(dir));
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
                file: self.shown.to_string(),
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
        if input.is_production || !self.is_production {
            self.found.entries.push(path);
        } else if !input.is_optional {
            self.found.development.insert(path);
        }
    }

    fn is_listed(&mut self, input: &Input, index: usize, name: &str) -> bool {
        let reference = Reference {
            name,
            is_type_only: matches!(input.kind, Kind::Config(_)),
            is_installed: true,
            is_development: !input.is_production,
            is_caught: false,
        };
        self.packages.credit(index, reference)
    }

    fn credit(&mut self, input: &Input, index: usize, name: &str) {
        if !self.is_listed(input, index, name) && self.is_reportable(input) {
            self.report("unlisted", index, name);
        }
    }

    fn package_or_file(&mut self, input: &Input, index: usize) {
        let dir = input.dir.as_ref().unwrap_or(&self.workspace.dir);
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
            let path = self.resolver.locate(&input.name, self.file);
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
        let dir = input.dir.as_ref().unwrap_or(&self.workspace.dir);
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
