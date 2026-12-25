//! Reads the `scripts` of `package.json`.

use std::collections::HashSet;

use serde_json::Value;

use super::{
    commands::{self, Context, Input, Kind},
    config::{Config, Workspace},
    gitignore,
    issues::Issue,
    lines::Position,
    packages::{Ignored, Packages, Reference},
    path::{is_in_node_modules, join, relative},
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
    pub issues: Vec<Issue>,
    /// The catalogs and packages in commands such as `pnpm dlx package@catalog:`.
    pub catalogs: Vec<(String, String)>,
}

/// Names that `package.json` can have for notes start with something else.
fn scripts_of(manifest: &Value) -> impl Iterator<Item = &str> {
    let scripts = manifest.get("scripts").and_then(Value::as_object);
    let scripts = scripts.into_iter().flatten();
    let is_word = |char: char| char.is_ascii_alphanumeric() || char == '_';
    let scripts = scripts.filter(move |(name, _)| name.starts_with(is_word));
    scripts.filter_map(|(_, script)| script.as_str())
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
        scripts.any(commands::runs_node_tests)
    };
    let root_workspace = workspaces.iter().find(|workspace| workspace.name == ".");
    let root_has_tests = root_workspace.is_some_and(has_tests);

    let mut found = Found::default();
    let ignored = ["ignoreDependencies", "ignoreBinaries", "ignoreUnresolved"]
        .map(|key| Ignored::new(config, workspaces, key));
    for (index, workspace) in workspaces.iter().enumerate() {
        let mut patterns = vec!["server.js".to_string()];
        if root_has_tests || has_tests(workspace) {
            patterns.extend(TESTS.map(String::from));
        }
        let file = join(&workspace.dir, "package.json");
        let owner = |dir: &str| packages.owner(dir);
        let manifests = |dir: &str| Some(&workspaces[owner(dir)?].manifest);
        let context = Context::new(root, &workspace.dir, &file, &workspace.manifest, &manifests);
        let inputs = commands::find(scripts_of(&workspace.manifest), &context);
        let mut reader = Reader {
            file: &file,
            workspace,
            index,
            workspaces,
            resolver,
            packages,
            ignored: &ignored,
            patterns,
            found: &mut found,
            seen: HashSet::new(),
            shown: relative(root, &file).unwrap_or(&file),
        };
        for input in inputs {
            reader.handle(&input);
        }
        let globs = workspace.globs(&reader.patterns);
        let entries = files.iter().filter(|file| globs.matches(file));
        found.entries.extend(entries.map(|file| join(root, file)));
    }
    found
}

struct Reader<'r, 'w> {
    /// The `package.json`, and its name in the report.
    file: &'r str,
    shown: &'r str,
    workspace: &'r Workspace,
    index: usize,
    workspaces: &'r [Workspace],
    resolver: &'r Resolver,
    packages: &'r mut Packages<'w>,
    ignored: &'r [Ignored; 3],
    /// Patterns for entry files.
    patterns: Vec<String>,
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
                if !self.packages.credit_binary(index, name) && !input.is_optional && !is_global() {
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
            Kind::Glob => {
                let dir = input.dir.as_ref().unwrap_or(&self.workspace.dir);
                let pattern = name.trim_start_matches('!');
                let mark = &name[..name.len() - pattern.len()];
                let pattern = join(dir, pattern);
                let pattern = relative(&self.workspace.dir, &pattern).unwrap_or(&pattern);
                self.patterns.push(format!("{mark}{pattern}"));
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

    fn is_listed(&mut self, index: usize, name: &str) -> bool {
        let reference = Reference {
            name,
            is_type_only: false,
            is_installed: true,
        };
        self.packages.credit(index, reference)
    }

    fn credit(&mut self, input: &Input, index: usize, name: &str) {
        if !self.is_listed(index, name) && !input.is_optional {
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
        if self.is_listed(index, name) {
            // A workspace can have a file that is only used like this.
            let path = self.resolver.locate(&input.name, self.file);
            let path = path.filter(|path| is_workspace && !is_in_node_modules(path));
            self.found.entries.extend(path);
        } else if !is_installed {
            self.file(input, index);
        } else if !input.is_optional {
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
                    self.found.entries.push(path);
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
                if !is_quiet && !input.is_optional && !gitignore::is_ignored(&path) {
                    self.report("unresolved", index, name);
                }
            }
        }
    }
}
