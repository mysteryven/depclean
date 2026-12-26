//! Finds unused and unlisted dependencies, with what the code was found to use.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::Path,
};

use rayon::iter::{IndexedParallelIterator, IntoParallelRefIterator, ParallelIterator};

use crate::{
    check,
    options::Options,
    package::{self, keys},
};

use super::{
    compilers::Reader,
    config::{Config, Workspace},
    files::is_own_code,
    follow::{read_file, Followed, UsedPackage},
    ignores::Ignores,
    issues::{Issue, Settings},
    packages::{self, Packages, Reference},
    path::{join, relative},
    published,
    resolve::{package_of, Resolver},
    uses::{self, declares, Dirs},
};

/// What is known about the project.
pub struct Check<'c> {
    pub root: &'c str,
    pub files: &'c [String],
    pub workspaces: &'c [Workspace],
    pub config: &'c Config,
    pub settings: &'c Settings,
    pub options: &'c Options,
    pub ignores: &'c Ignores<'c>,
    pub resolver: &'c Resolver,
    pub reader: &'c Reader<'c>,
    pub names: &'c uses::Names,
    /// The files in use.
    pub modules: &'c BTreeMap<String, Followed>,
    /// All files.
    pub project: &'c HashSet<String>,
}

impl Check<'_> {
    pub fn find_issues(&self, packages: &mut Packages) -> Result<Vec<Issue>, String> {
        let Self {
            root,
            files,
            workspaces,
            config,
            settings,
            options,
            ignores,
            resolver,
            reader,
            names,
            modules,
            project,
        } = self;
        let mut finder = PackageFinder {
            root,
            config,
            settings,
            ignores,
            packages,
            issues: Vec::new(),
            imported: HashSet::new(),
            incomplete: HashSet::new(),
        };
        let used: HashSet<&str> = modules.keys().map(String::as_str).collect();
        // The other half makes more of code that is invalid.
        let mut seen = uses::Seen {
            names,
            done: HashSet::new(),
            named: HashMap::new(),
        };
        for (path, followed) in *modules {
            if project.contains(path) || resolver.git.is_ignored(path) {
                finder.read(path, followed, &|_| true, true);
                seen.done.extend(followed.is_valid.then_some(path.as_str()));
                seen.named.insert(path, followed.named.clone());
            }
        }
        let dirs = Dirs::new(root, files, workspaces);
        let is_production = config.mode.is_production();
        let reports_files = settings.has("files");
        if !is_production && !reports_files {
            // Not every way to start a file is known, so all of them count,
            // unless the report says that they are unused.
            let others = project
                .par_iter()
                .filter(|file| !modules.contains_key(*file));
            let others = others.map(|file| (file, read_file(file, resolver, reader, names)));
            for (path, followed) in others.collect::<BTreeMap<_, _>>() {
                let nested = dirs.nested(path);
                let is_counted = |name: &str| !nested.is_some_and(|own| declares(own, name));
                finder.read(path, &followed, &is_counted, nested.is_none());
                seen.done.extend(followed.is_valid.then_some(path.as_str()));
                seen.named.insert(path, followed.named);
            }
        }
        // What makes the missing code can take it from other workspaces.
        for workspace in &finder.incomplete {
            let packages = &mut finder.packages;
            packages.credit_dependencies(*workspace, &finder.imported);
        }
        let scope = match (is_production, reports_files) {
            (true, _) => uses::Scope::Production(&used),
            (false, true) => uses::Scope::Used(&used),
            (false, false) => uses::Scope::All,
        };
        uses::find(root, files, &dirs, &scope, &seen, options, finder.packages)?;
        finder.finish(workspaces, options)
    }
}

/// Finds unlisted dependencies that the published types need.
pub fn find_published(
    root: &str,
    workspaces: &[Workspace],
    packages: &mut Packages,
    ignores: &Ignores,
) -> Vec<Issue> {
    let needed = workspaces.par_iter().enumerate();
    let needed = needed.filter(|(_, workspace)| workspace.is_included);
    let needed = needed.map(|(index, workspace)| (index, published::find(workspace)));
    let mut seen = HashSet::new();
    let mut issues = Vec::new();
    for (workspace, needed) in needed.collect::<Vec<_>>() {
        for package in needed {
            let reference = Reference {
                name: &package.name,
                is_type_only: true,
                is_installed: package.is_installed,
                is_published: true,
                is_development: false,
                is_caught: false,
            };
            let is_listed = packages.credit(workspace, reference);
            let file = relative(root, &package.file).unwrap_or(&package.file);
            if is_listed || ignores.has("unlisted", file, workspace, &package.name) {
                continue;
            }
            if seen.insert((file.to_string(), package.name.clone())) {
                issues.push(packages::unlisted(file, &package.name, package.position));
            }
        }
    }
    issues
}

/// Finds unused, unlisted and optional dependencies.
struct PackageFinder<'f, 'w> {
    root: &'f str,
    config: &'f Config,
    settings: &'f Settings,
    ignores: &'f Ignores<'f>,
    packages: &'f mut Packages<'w>,
    issues: Vec<Issue>,
    /// The packages that any code imports.
    imported: HashSet<String>,
    /// The workspaces with imports of code that isn't there.
    incomplete: HashSet<usize>,
}

impl PackageFinder<'_, '_> {
    /// Records the packages that a file uses.
    fn read(
        &mut self,
        path: &str,
        followed: &Followed,
        is_counted: &dyn Fn(&str) -> bool,
        is_reported: bool,
    ) {
        let Some((workspace, file)) = self.packages.owner(path).zip(relative(self.root, path))
        else {
            return;
        };
        let imports = &followed.module.imports;
        let imported = followed.packages.iter();
        self.imported
            .extend(imported.map(|package| package.name.clone()));
        let mut missing = followed.missing.iter().map(|index| &imports[*index]);
        if missing.any(|import| is_own_code(&import.specifier)) {
            self.incomplete.insert(workspace);
        }
        let mut references = Vec::new();
        for UsedPackage {
            import,
            name,
            is_installed,
        } in &followed.packages
        {
            let import = &imports[*import];
            references.push((name.as_str(), true, *is_installed, import, import.position));
        }
        for index in &followed.files {
            let import = &imports[*index];
            let name = package_of(&import.specifier);
            if let Some(name) = name.filter(|name| self.packages.is_known(workspace, name)) {
                references.push((name, false, true, import, import.first));
            }
        }
        let is_strict = self.config.mode.is_strict();
        let mut seen = HashSet::new();
        for (name, is_external, is_installed, import, position) in references {
            if !is_counted(name) {
                continue;
            }
            let is_listed = self.packages.credit(
                workspace,
                Reference {
                    name,
                    is_type_only: import.is_type_only,
                    is_installed,
                    is_published: false,
                    is_development: is_external && import.is_type_only && is_strict,
                    is_caught: import.is_caught,
                },
            );
            let is_tagged = !import.tags.is_empty() && self.settings.is_ignored(&import.tags);
            if is_reported
                && !is_listed
                && !is_tagged
                && !self.ignores.has("unlisted", file, workspace, name)
                && seen.insert(name)
            {
                self.issues.push(packages::unlisted(file, name, position));
            }
        }
    }

    fn finish(mut self, workspaces: &[Workspace], options: &Options) -> Result<Vec<Issue>, String> {
        let Self {
            root,
            packages,
            ignores,
            ..
        } = self;
        let found = packages.find_issues(root).into_iter();
        self.issues.extend(found.filter(|issue| {
            let workspace = packages.owner(&join(root, &issue.file));
            !workspace.is_some_and(|workspace| {
                // TypeScript isn't needed twice either.
                let is_repeated = issue.kind == "devDependencies"
                    && matches!(issue.symbol.as_str(), "knip" | "typescript")
                    && keys(&workspaces[workspace].manifest, "dependencies")
                        .contains(&issue.symbol);
                !is_repeated && ignores.has(issue.kind, &issue.file, workspace, &issue.symbol)
            })
        }));
        let ignored = check::Ignored::new(options)?;
        let installed = package::Packages::default();
        self.issues.retain(|issue| {
            let is_missing = issue.kind == "unlisted";
            !(is_missing && options.skip_missing
                || ignored.has(&issue.symbol, &installed, Path::new(root)))
        });
        Ok(self.issues)
    }
}
