//! Reads the commands in code. They run in the directory of the file.

use super::{
    commands::{self, Context},
    config::{Config, Workspace},
    glob::{escape, is_glob, Globs},
    ignores::Ignores,
    inputs::{Handler, Input, Kind},
    packages::Packages,
    path::{dirname, join, relative},
    plugins::Found,
    resolve::Resolver,
};

pub struct CodeReader<'r> {
    root: &'r str,
    workspaces: &'r [Workspace],
    files: &'r [String],
    resolver: &'r Resolver,
    config: &'r Config,
    ignores: &'r Ignores<'r>,
}

impl<'r> CodeReader<'r> {
    pub fn new(
        root: &'r str,
        config: &'r Config,
        workspaces: &'r [Workspace],
        files: &'r [String],
        resolver: &'r Resolver,
        ignores: &'r Ignores<'r>,
    ) -> Self {
        Self {
            root,
            workspaces,
            files,
            resolver,
            config,
            ignores,
        }
    }

    /// Returns the files that the commands start.
    pub fn read(
        &self,
        file: &str,
        scripts: &[&str],
        packages: &mut Packages,
        found: &mut Found,
    ) -> Vec<String> {
        let Some(index) = packages.owner(file) else {
            return Vec::new();
        };
        let workspace = &self.workspaces[index];
        let is_production = self.config.mode.is_production();
        let dir = dirname(file);
        let owner = |dir: &str| packages.owner(dir);
        let manifests = |dir: &str| Some(&self.workspaces[owner(dir)?].manifest);
        let mut context = Context::new(self.root, dir, file, &workspace.manifest, &manifests);
        context.manifest_dir = Some(workspace.dir.clone());
        let inputs = commands::find(scripts, &context);

        let workspaces = self.workspaces;
        let mut handler = Handler::new(
            self.root,
            workspaces,
            self.resolver,
            packages,
            is_production,
        );
        let mut entries = Vec::new();
        for input in inputs {
            let dir = input.dir.unwrap_or_else(|| dir.to_string());
            let kind = match input.kind {
                Kind::Glob if is_glob(&input.name) => {
                    let pattern = join(&escape(&dir), &input.name);
                    let globs = Globs::new(relative(&escape(self.root), &pattern));
                    let files = self.files.iter().filter(|file| globs.matches(file));
                    entries.extend(files.map(|file| join(self.root, file)));
                    continue;
                }
                Kind::Glob => Kind::File,
                Kind::Catalog(catalog) => {
                    found.catalogs.push((catalog, input.name));
                    continue;
                }
                kind => kind,
            };
            let input = Input {
                kind,
                dir: Some(dir),
                is_production: input.is_production || is_production,
                ..input
            };
            entries.extend(handler.handle(&input, file, index));
        }
        found.issues.extend(handler.take_issues(self.ignores));
        entries
    }
}
