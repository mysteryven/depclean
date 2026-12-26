//! Follows what files use to other files.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs,
    path::Path,
};

use rayon::iter::{IntoParallelIterator, ParallelIterator};

use super::{
    calls::{Base, Pattern, Tool},
    compilers::Reader,
    config::Workspace,
    glob::{escape, Globs},
    imports::{self, Kind, Module},
    packages::Packages,
    path::{dirname, is_declaration, is_in_node_modules, join, relative},
    resolve::{Resolver, Subpath, Target},
    scripts,
    tools::{self},
    uses::{self},
};

pub struct UsedPackage {
    pub import: usize,
    pub name: String,
    pub is_installed: bool,
}

/// A module, and the file that each of its imports resolves to.
pub struct Followed {
    pub is_valid: bool,
    /// The packages that it names, also in other ways than imports.
    pub named: Vec<usize>,
    pub module: Module,
    pub targets: Vec<Option<String>>,
    /// The imports of files that don't exist.
    pub missing: Vec<usize>,
    /// The imports of files of the project, also those that aren't modules.
    pub files: Vec<usize>,
    /// The imports of packages.
    pub packages: Vec<UsedPackage>,
}

/// The directory of a package, and a key in its `exports` or `imports`.
pub type UsedSubpaths = HashSet<(String, String)>;

/// Declaration files of subpaths, with the files that imports of them lead to.
pub type Declared = HashMap<String, BTreeSet<String>>;

/// Reads a file, and finds what its imports lead to.
pub fn read_file(
    file: &str,
    resolver: &Resolver,
    reader: &Reader,
    names: &uses::Names,
) -> Followed {
    let source = fs::read(file).unwrap_or_default();
    let module = reader.read(file, &String::from_utf8_lossy(&source));
    let is_valid = module.is_some();
    let module = module.unwrap_or_default();
    let mut missing = Vec::new();
    let mut packages = Vec::new();
    let mut files = Vec::new();
    let imports = module.imports.iter().enumerate();
    let targets = imports.map(|(index, import)| {
        match resolver.resolve(&import.specifier, file) {
            Target::File(path) => {
                files.push(index);
                return reader.accepts(&path).then_some(path);
            }
            Target::Declaration(path) if import.is_type_only => {
                files.push(index);
                return Some(path);
            }
            Target::Missing | Target::Declaration(_)
                if !import.is_optional && import.kind != Kind::Augment =>
            {
                missing.push(index);
            }
            Target::Package { name, is_installed }
                if (is_installed || !import.is_optional) && import.kind != Kind::Augment =>
            {
                packages.push(UsedPackage {
                    import: index,
                    name,
                    is_installed,
                });
            }
            _ => {}
        }
        None
    });
    let targets = targets.collect();
    Followed {
        is_valid,
        named: names.find(&source),
        module,
        targets,
        missing,
        files,
        packages,
    }
}

/// Follows what files use to other files.
pub struct Follower<'r, 'w> {
    pub root: &'r str,
    pub workspaces: &'r [Workspace],
    pub files: &'r [String],
    pub resolver: &'r Resolver,
    pub reader: &'r Reader<'r>,
    pub names: &'r uses::Names,
    pub tools: HashSet<Tool>,
    pub code: scripts::CodeReader<'r>,
    pub entries: HashSet<String>,
    pub project: HashSet<String>,
    /// Entries that aren't in the configuration, but something runs or loads.
    pub started: HashSet<String>,
    pub packages: &'r mut Packages<'w>,
    pub found: &'r mut tools::Found,
}

impl Follower<'_, '_> {
    /// Finds the files that the commands and patterns in a module lead to.
    fn start(&mut self, file: &str, module: &Module) -> Vec<String> {
        let calls = &module.calls;
        let scripts = calls
            .scripts
            .iter()
            .filter(|(tool, _)| self.tools.contains(tool));
        let scripts: Vec<&str> = scripts.map(|(_, script)| script.as_str()).collect();
        let mut entries = match scripts.is_empty() {
            true => Vec::new(),
            false => self.code.read(file, &scripts, self.packages, self.found),
        };
        let mut found = Vec::new();
        let patterns = calls.patterns.iter();
        for pattern in patterns.filter(|pattern| self.tools.contains(&pattern.tool)) {
            let files = self.expand(file, pattern);
            match pattern.is_text {
                true => found.extend(files),
                false => entries.extend(files),
            }
        }
        let is_wanted = |file: &String| self.reader.accepts(file) && !is_in_node_modules(file);
        entries.retain(is_wanted);
        found.retain(is_wanted);
        for entry in &entries {
            self.project.insert(entry.clone());
            self.entries.insert(entry.clone());
            self.started.insert(entry.clone());
        }
        entries.extend(found);
        entries
    }

    /// Finds the files that patterns in a file stand for.
    fn expand(&self, file: &str, pattern: &Pattern) -> Vec<String> {
        let dir = dirname(file);
        let owner = self.packages.owner(file);
        let workspace = owner.map_or(self.root, |index| &self.workspaces[index].dir);
        let base = match &pattern.base {
            Base::File => dir.to_string(),
            Base::Workspace(dir) => join(workspace, dir),
            Base::Import(name) if name.starts_with(['.', '/']) => join(dir, name),
            Base::Import(name) => {
                let mut dirs = self.resolver.expand(name, dir).into_iter();
                match dirs.find(|dir| dir != name && Path::new(dir).exists()) {
                    Some(dir) => dir.trim_end_matches('/').to_string(),
                    None => return Vec::new(),
                }
            }
        };
        let globs = pattern.globs.iter().flat_map(|glob| {
            let (mark, glob) = match glob.strip_prefix('!') {
                Some(glob) => ("!", glob),
                None => ("", glob.as_str()),
            };
            let globs = match (&pattern.base, glob.strip_prefix('/')) {
                (Base::File, Some(glob)) => vec![join(&escape(workspace), glob)],
                (Base::File, None) => {
                    let globs = self.resolver.expand(glob, dir).into_iter();
                    // Aliases lead to paths, where the root isn't a pattern.
                    let globs = globs.map(|glob| match relative(self.root, &glob) {
                        Some(path) => join(&escape(self.root), path),
                        None => glob,
                    });
                    globs.collect()
                }
                _ => vec![glob.to_string()],
            };
            let globs = globs.into_iter().map(|glob| join(&escape(&base), &glob));
            let root = escape(self.root);
            let globs = globs.filter_map(move |glob| relative(&root, &glob).map(String::from));
            globs.map(move |glob| format!("{mark}{glob}"))
        });
        let globs = Globs::new(globs);
        let files = globs.find(self.files).into_iter();
        let files = files.map(|file| join(self.root, file));
        let files = files.filter(|file| match (&pattern.filter, relative(&base, file)) {
            (Some(filter), Some(path)) => filter.is_match(&format!("./{path}")),
            _ => true,
        });
        files.collect()
    }

    /// Files that `package.json` has for a subpath are entry files once it's used.
    /// Returns the new ones. `target` is what the import leads to.
    fn claim(
        &mut self,
        subpath: Subpath,
        target: Option<&String>,
        subpaths: &mut UsedSubpaths,
        declared: &mut Declared,
    ) -> Vec<String> {
        let mut added = Vec::new();
        for file in subpath.files {
            let code = target.filter(|target| **target != file);
            if let Some(code) = code.filter(|_| is_declaration(&file)) {
                let codes = declared.entry(file.clone()).or_default();
                codes.insert(code.clone());
            }
            let is_wanted = self.reader.accepts(&file)
                && !is_in_node_modules(&file)
                && !self.entries.contains(&file);
            if is_wanted && !self.resolver.git.is_ignored(&file) {
                self.project.insert(file.clone());
                self.entries.insert(file.clone());
                added.push(file);
            }
        }
        subpaths.insert((subpath.dir, subpath.key));
        added
    }

    /// Follows the imports, one level at a time.
    pub fn follow(&mut self) -> (BTreeMap<String, Followed>, UsedSubpaths, Declared) {
        let Self {
            resolver,
            reader,
            names,
            ..
        } = *self;
        let mut subpaths = UsedSubpaths::new();
        let mut declared = Declared::new();
        for (specifier, file) in std::mem::take(&mut self.found.specifiers) {
            if let Some(subpath) = resolver.subpath(&specifier, &file, None) {
                self.claim(subpath, None, &mut subpaths, &mut declared);
            }
        }
        // The same import in the same directory is about the same subpath.
        let mut seen_specifiers = HashSet::new();
        let mut seen = self.entries.clone();
        let mut modules = BTreeMap::new();
        let mut level: Vec<String> = self.entries.iter().cloned().collect();
        while !level.is_empty() {
            let found = level.into_par_iter().map(|file| {
                let followed = read_file(&file, resolver, reader, names);
                (file, followed)
            });
            level = Vec::new();
            for (file, followed) in found.collect::<Vec<_>>() {
                for (import, target) in followed.module.imports.iter().zip(&followed.targets) {
                    let key = (dirname(&file).to_string(), import.specifier.clone());
                    let is_relative = import.specifier.starts_with('.');
                    if !is_relative && seen_specifiers.insert(key) {
                        let found = resolver.subpath(&import.specifier, &file, target.as_deref());
                        let files = found.map(|subpath| {
                            self.claim(subpath, target.as_ref(), &mut subpaths, &mut declared)
                        });
                        let files = files.into_iter().flatten();
                        level.extend(files.filter(|file| seen.insert(file.clone())));
                    }
                    let Some(target) = target else {
                        continue;
                    };
                    if import.kind == Kind::Entry {
                        self.started.insert(target.clone());
                        self.project.insert(target.clone());
                        self.entries.insert(target.clone());
                    }
                    if seen.insert(target.clone()) {
                        level.push(target.clone());
                    }
                }
                if self.project.contains(&file) {
                    let found = self.start(&file, &followed.module).into_iter();
                    level.extend(found.filter(|file| seen.insert(file.clone())));
                }
                modules.insert(file, followed);
            }
        }
        (modules, subpaths, declared)
    }
}

/// Declares globals, so nothing has to import it.
pub fn is_ambient(file: &str) -> bool {
    is_declaration(file)
        && fs::read_to_string(file)
            .ok()
            .and_then(|source| imports::find(file, &source))
            .is_some_and(|imports| !imports.has_exports)
}
