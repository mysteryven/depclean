//! What scripts and the configuration of tools use, and what that leads to.

use std::{collections::HashSet, path::Path};

use serde_json::Value;

use super::{
    commands,
    config::Workspace,
    ignores::Ignores,
    issues::Issue,
    lines::Position,
    packages::{Packages, Reference},
    path::{dirname, is_in_node_modules, join, relative},
    resolve::{installed_name, is_package, package_of, Resolver},
};

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Binary,
    Package,
    /// A package or a file, as in an import.
    Module,
    File,
    /// A pattern for entry files.
    Glob,
    /// The configuration of a tool, by its name.
    Config(&'static str),
    /// A package in a catalog of pnpm.
    Catalog(String),
    /// Imports of the name lead to one of these.
    Alias(Vec<String>),
    /// The name is not an issue, for a setting such as `ignoreDependencies`.
    Ignore(&'static str),
}

/// Something that a script or a configuration file uses.
#[derive(Clone, Debug, PartialEq)]
pub struct Input {
    pub kind: Kind,
    pub name: String,
    /// It's fine if it isn't there.
    pub is_optional: bool,
    pub is_production: bool,
    /// Only the types of a package.
    pub is_type_only: bool,
    /// The workspace of the file can list the package too, not only that of `dir`.
    pub is_shared: bool,
    /// Where it is used, unless that's where the file is.
    pub dir: Option<String>,
}

impl Input {
    pub fn new(kind: Kind, name: impl Into<String>) -> Self {
        Self {
            kind,
            name: name.into(),
            is_optional: false,
            is_production: false,
            is_type_only: false,
            is_shared: false,
            dir: None,
        }
    }

    pub fn package(name: impl Into<String>) -> Self {
        Self::new(Kind::Package, name)
    }

    pub fn module(name: impl Into<String>) -> Self {
        Self::new(Kind::Module, name)
    }

    pub fn entry(pattern: impl Into<String>) -> Self {
        Self::new(Kind::Glob, pattern)
    }

    pub fn config(tool: &'static str, path: impl Into<String>) -> Self {
        Self::new(Kind::Config(tool), path)
    }

    pub fn optional(mut self, is_optional: bool) -> Self {
        self.is_optional = is_optional;
        self
    }

    pub fn production(mut self) -> Self {
        self.is_production = true;
        self
    }

    pub fn at(mut self, dir: Option<String>) -> Self {
        self.dir = dir;
        self
    }

    pub fn within(self, dir: &str) -> Self {
        self.at(Some(dir.to_string()))
    }
}

/// Finds the files that inputs lead to, and records which packages they use.
pub struct Handler<'r, 'w> {
    pub root: &'r str,
    pub workspaces: &'r [Workspace],
    pub resolver: &'r Resolver,
    pub packages: &'r mut Packages<'w>,
    pub is_production: bool,
    /// The issues, with the workspace that each one is about.
    issues: Vec<(usize, Issue)>,
    /// What inputs name, and the file that is for resolving it.
    pub specifiers: Vec<(String, String)>,
    seen: HashSet<(&'static str, String, String)>,
}

/// An input with where it comes from.
#[derive(Clone, Copy)]
struct Use<'u> {
    input: &'u Input,
    file: &'u str,
    /// The directory that paths are relative to.
    dir: &'u str,
    workspace: usize,
}

impl<'r, 'w> Handler<'r, 'w> {
    pub fn new(
        root: &'r str,
        workspaces: &'r [Workspace],
        resolver: &'r Resolver,
        packages: &'r mut Packages<'w>,
        is_production: bool,
    ) -> Self {
        Self {
            root,
            workspaces,
            resolver,
            packages,
            is_production,
            issues: Vec::new(),
            specifiers: Vec::new(),
            seen: HashSet::new(),
        }
    }

    pub fn take_issues(self, ignores: &Ignores) -> Vec<Issue> {
        let issues = self.issues.into_iter().filter(|(workspace, issue)| {
            !ignores.has(issue.kind, &issue.file, *workspace, &issue.symbol)
        });
        let with_workspace = |(workspace, issue): (usize, Issue)| Issue {
            workspace: Some(self.workspaces[workspace].name.clone()),
            ..issue
        };
        issues.map(with_workspace).collect()
    }

    /// Returns the file of the project that `input` in `file` leads to.
    pub fn handle(&mut self, input: &Input, file: &str, workspace: usize) -> Option<String> {
        let dir = input.dir.as_deref();
        let owner = dir.and_then(|dir| self.packages.owner(dir));
        let owner = owner.or_else(|| self.packages.owner(file));
        let used = Use {
            input,
            file,
            dir: dir.unwrap_or(dirname(file)),
            workspace: owner.unwrap_or(workspace),
        };
        let name = &input.name;
        let near = dir.map_or(file.to_string(), |dir| join(dir, "package.json"));
        self.specifiers.push((name.clone(), near));
        match input.kind {
            Kind::Binary => self.binary(used),
            Kind::Package => match package_name(name) {
                Some(package) if self.credit(used, &package) => self.locate(used),
                Some(_) => None,
                None => self.file(used),
            },
            Kind::Module | Kind::Config(_) => self.package_or_file(used),
            Kind::File if is_in_node_modules(name) => self.package_or_file(used),
            Kind::File => self.file(used),
            // A file that has to be there, as patterns aren't for this.
            Kind::Glob => self.file(used),
            Kind::Catalog(_) | Kind::Alias(_) | Kind::Ignore(_) => None,
        }
    }

    fn binary(&mut self, used: Use) -> Option<String> {
        let name = &used.input.name;
        let is_global = || {
            let setting = self.workspaces[used.workspace].setting("ignoreGlobalBinaries");
            setting.and_then(Value::as_bool) != Some(false)
                && commands::GLOBAL_BINARIES.contains(&name.as_str())
        };
        let is_reported = self.is_reportable(used.input) && !is_global();
        let is_development = !used.input.is_production;
        let packages = &mut self.packages;
        if !packages.credit_binary(used.workspace, name, is_development) && is_reported {
            self.report("binaries", used, name);
        }
        None
    }

    fn report(&mut self, kind: &'static str, used: Use, name: &str) {
        let file = relative(self.root, used.file).unwrap_or(used.file);
        let key = (kind, file.to_string(), name.to_string());
        if self.seen.insert(key) {
            let issue = Issue {
                workspace: None,
                kind,
                file: file.to_string(),
                symbol: name.to_string(),
                parent: None,
                symbol_kind: "unknown",
                position: Position::default(),
                symbols: Vec::new(),
            };
            self.issues.push((used.workspace, issue));
        }
    }

    fn is_reportable(&self, input: &Input) -> bool {
        !input.is_optional && (input.is_production || !self.is_production)
    }

    fn is_listed(&mut self, used: Use, name: &str) -> bool {
        let input = used.input;
        let reference = Reference {
            name,
            is_type_only: input.is_type_only || matches!(input.kind, Kind::Config(_)),
            is_installed: true,
            is_published: false,
            is_development: !input.is_production,
            is_caught: false,
        };
        let is_listed = self.packages.credit(used.workspace, reference);
        let owner = self.packages.owner(used.file).filter(|_| input.is_shared);
        match owner.filter(|owner| *owner != used.workspace) {
            Some(owner) => self.packages.credit(owner, reference) || is_listed,
            None => is_listed,
        }
    }

    fn credit(&mut self, used: Use, name: &str) -> bool {
        let is_listed = self.is_listed(used, name);
        if !is_listed && self.is_reportable(used.input) {
            self.report("unlisted", used, name);
        }
        is_listed
    }

    /// The file in a workspace that is used by the name of its package.
    fn locate(&self, used: Use) -> Option<String> {
        let path = self.resolver.locate(&used.input.name, used.file)?;
        (!is_in_node_modules(&path) && !self.resolver.git.is_ignored(&path)).then_some(path)
    }

    fn package_or_file(&mut self, used: Use) -> Option<String> {
        let Use { input, dir, .. } = used;
        let is_file = || Path::new(&join(dir, &input.name)).is_file();
        let name = package_name(&input.name);
        let name = name.filter(|_| !matches!(input.kind, Kind::Config(_)) || !is_file());
        let Some(name) = name else {
            return self.file(used);
        };
        let is_workspace = self.packages.is_workspace(&name);
        let is_installed = is_workspace || self.packages.is_installed(&name, dir);
        if self.is_listed(used, &name) {
            // A workspace can have a file that is only used like this.
            return is_workspace.then(|| self.locate(used)).flatten();
        }
        if !is_installed {
            return self.file(used);
        }
        if self.is_reportable(input) {
            self.report("unlisted", used, &name);
        }
        None
    }

    fn file(&mut self, used: Use) -> Option<String> {
        let Use { input, dir, .. } = used;
        let name = &input.name;
        let near = join(dir, "file.ts");
        let path = match name.starts_with(['#', '~', '@']) || crate::path::is_absolute(name) {
            true => name.clone(),
            // Only a directory, and not a file with the same name.
            false if name.ends_with('/') => format!("{}/", join(dir, name)),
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
                return (!self.resolver.git.is_ignored(&path)).then_some(path);
            }
            Some(path) => {
                let package = installed_name(&path);
                if is_package(&package) {
                    self.credit(used, &package);
                }
            }
            None if is_in_node_modules(name) => {
                self.credit(used, &installed_name(name));
            }
            None if !path.starts_with('#') && !crate::path::is_absolute(&path) => {
                if let Some(package) = package_of(name) {
                    self.credit(used, package);
                }
            }
            None => {
                let is_quiet = matches!(input.kind, Kind::File | Kind::Config(_));
                if !is_quiet && self.is_reportable(input) && !self.resolver.git.is_ignored(&path) {
                    self.report("unresolved", used, name);
                }
            }
        }
        None
    }
}

/// The package that a specifier or a path in `node_modules` is about.
fn package_name(specifier: &str) -> Option<String> {
    match is_in_node_modules(specifier) {
        true => Some(installed_name(specifier)),
        false => package_of(specifier).map(String::from),
    }
}
