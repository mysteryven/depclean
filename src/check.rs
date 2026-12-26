//! Walks a project and compares what it uses with what it declares.

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

use globset::{GlobBuilder, GlobMatcher};
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use rayon::iter::{IntoParallelRefIterator, ParallelIterator};
use regex::bytes::Regex;
use serde_json::{Map, Value};

use crate::{
    mentions::{self, Kind},
    options::Options,
    package::{implied_by, is_core_module, keys, read_json, Packages},
    parsers::{describe_io_error, parse_file, Context, Parser},
    scan::Detectors,
    special::{self, Special},
};

/// Paths are listed by package name.
type Uses = Map<String, Value>;

#[derive(Debug, Default)]
pub struct Report {
    pub dependencies: Vec<String>,
    pub dev_dependencies: Vec<String>,
    pub missing: Uses,
    pub using: Uses,
    pub invalid_files: Map<String, Value>,
    pub invalid_dirs: Map<String, Value>,
}

impl Report {
    pub fn has_issue(&self) -> bool {
        !(self.dependencies.is_empty()
            && self.dev_dependencies.is_empty()
            && self.missing.is_empty())
    }

    pub fn to_json(&self) -> Value {
        serde_json::json!({
            "dependencies": self.dependencies,
            "devDependencies": self.dev_dependencies,
            "missing": self.missing,
            "using": self.using,
            "invalidFiles": self.invalid_files,
            "invalidDirs": self.invalid_dirs,
        })
    }
}

pub fn check(root: &Path, options: &Options) -> Result<Report, String> {
    let manifest = read_json(&root.join("package.json"))?;
    let packages = Packages::default();
    let ignored = Ignored::new(options)?;
    let is_checked = |name: &String| !ignored.has(name, &packages, root);
    let declared = |property| -> Vec<String> {
        let names = keys(&manifest, property).into_iter();
        names.filter(is_checked).collect()
    };
    let deps = declared("dependencies");
    let dev_deps = declared("devDependencies");
    let mut all_deps = deps.clone();
    all_deps.extend(dev_deps.iter().filter(|dep| !deps.contains(dep)).cloned());

    let mut report = Report::default();
    let ignorer = build_ignorer(root, options)?;
    let mut files = Vec::new();
    let mut nested = Vec::new();
    walk(
        root,
        &ignorer,
        &mut files,
        &mut nested,
        &mut report.invalid_dirs,
    );

    let checker = Checker::new(root, &manifest, &all_deps, &packages, options)?;
    let results: Vec<_> = files
        .par_iter()
        .map(|file| checker.check_file(file, root))
        .collect();

    for (file, (using, error)) in files.iter().zip(results) {
        for name in using {
            add_use(&mut report.using, name, file);
        }
        if let Some(error) = error {
            let file = file.to_string_lossy().into_owned();
            report.invalid_files.insert(file, error.into());
        }
    }

    if checker.index.is_some() {
        if manifest.get("workspaces").is_some() || root.join("pnpm-workspace.yaml").exists() {
            checker.add_workspaces(nested, &ignorer, &mut report.using);
        }
        mentions::add_companions(&mut report.using, &all_deps);
    }

    let is_unused = |dep: &String| !report.using.contains_key(dep);
    report.dependencies = deps.iter().filter(|dep| is_unused(dep)).cloned().collect();
    report.dev_dependencies = dev_deps
        .iter()
        .filter(|dep| is_unused(dep))
        .cloned()
        .collect();
    if !options.skip_missing {
        let mut known = all_deps;
        known.extend(keys(&manifest, "peerDependencies"));
        known.extend(keys(&manifest, "optionalDependencies"));
        for (name, files) in &report.using {
            if !known.contains(name) && is_checked(name) {
                report.missing.insert(name.clone(), files.clone());
            }
        }
    }
    Ok(report)
}

fn add_use(using: &mut Uses, name: String, file: &Path) {
    let paths = using
        .entry(name)
        .or_insert_with(|| Value::Array(Vec::new()));
    if let Value::Array(paths) = paths {
        paths.push(file.to_string_lossy().into());
    }
}

/// Which packages the options leave out.
pub struct Ignored {
    names: Patterns,
    has_binaries: bool,
}

impl Ignored {
    pub fn new(options: &Options) -> Result<Self, String> {
        Ok(Self {
            names: Patterns::new(&options.ignores)?,
            has_binaries: options.ignore_bin_package,
        })
    }

    pub fn has(&self, name: &str, packages: &Packages, dir: &Path) -> bool {
        self.names.matches(name) || self.has_binaries && packages.has_bin(name, dir)
    }
}

/// Which code still has to be read.
pub struct Reads<'a> {
    /// Code without this text can't have any of the packages.
    pub text: Regex,
    /// The imports of these files are known already.
    pub done: &'a HashSet<&'a str>,
    /// These are known not to have the text.
    pub skipped: HashSet<&'a str>,
}

pub struct Checker<'a> {
    deps: &'a [String],
    parsers: ParserMap,
    specials: Vec<Special>,
    /// For finding mentions, unless that is off.
    index: Option<mentions::Index<'a>>,
    detectors: Detectors,
    imports: Value,
    packages: &'a Packages,
    /// Which code to look for imports in.
    pub reads: Option<&'a Reads<'a>>,
}

impl<'a> Checker<'a> {
    /// `deps` are the declared packages to look for.
    pub fn new(
        root: &Path,
        manifest: &Value,
        deps: &'a [String],
        packages: &'a Packages,
        options: &Options,
    ) -> Result<Self, String> {
        // A list of detectors asks for these and no others, as in depcheck.
        let is_complete = options.specials.is_none();
        Ok(Self {
            deps,
            parsers: ParserMap::new(options)?,
            specials: match &options.specials {
                Some(names) => names
                    .iter()
                    .filter_map(|name| special::by_name(name))
                    .collect(),
                None => special::SPECIALS
                    .iter()
                    .map(|(_, special)| *special)
                    .collect(),
            },
            detectors: match &options.detectors {
                Some(names) => Detectors::from_names(names),
                None => Detectors {
                    express_view_engine: is_complete,
                    literals: is_complete,
                    ..Detectors::defaults()
                },
            },
            index: is_complete.then(|| mentions::Index::new(deps, packages, root)),
            imports: manifest.get("imports").cloned().unwrap_or_default(),
            packages,
            reads: None,
        })
    }

    /// Workspaces can use what the root declares. Whatever they declare
    /// themselves is up to them, and so is what they are missing.
    fn add_workspaces(&self, mut nested: Vec<PathBuf>, ignorer: &Gitignore, using: &mut Uses) {
        while let Some(root) = nested.pop() {
            let mut files = Vec::new();
            walk(&root, ignorer, &mut files, &mut nested, &mut Map::new());
            let manifest = read_json(&root.join("package.json")).unwrap_or_default();
            let mut own = keys(&manifest, "dependencies");
            own.extend(keys(&manifest, "devDependencies"));
            let results: Vec<_> = files
                .par_iter()
                .map(|file| self.check_file(file, &root).0)
                .collect();
            for (file, names) in files.iter().zip(results) {
                for name in names {
                    if self.deps.contains(&name) && !own.contains(&name) {
                        add_use(using, name, file);
                    }
                }
            }
        }
    }

    /// Returns the packages the file uses, and an error if it is invalid.
    /// `root` is the directory of the package the file is in.
    pub fn check_file(&self, path: &Path, root: &Path) -> (Vec<String>, Option<String>) {
        let context = Context {
            deps: self.deps,
            detectors: &self.detectors,
            imports: &self.imports,
        };
        let mut found = Vec::new();
        let mut error = None;
        for parser in self.parsers.get(path) {
            if let Some(names) = self.check_known(path, parser) {
                found.extend(names);
                continue;
            }
            let parsed = parse_file(path, parser, &context);
            found.extend(parsed.found);
            error = parsed.error.or(error);
        }
        match self.check_special(path, root) {
            Ok(names) => found.extend(names),
            Err(message) => error = Some(message),
        }

        let mentions = self.index.as_ref().zip(Kind::of(path, root));
        if let Some((index, kind)) = mentions {
            let source = fs::read(path).unwrap_or_default();
            let source = String::from_utf8_lossy(&source);
            let names = mentions::find(path, kind, &source, index);
            found.extend(names);
        }

        // Using a package also uses the peer and optional dependencies it has.
        let implied: Vec<String> = found
            .iter()
            .filter_map(|name| Some((name, self.packages.find(name, root)?)))
            .flat_map(|(name, package)| {
                if self.reads.is_some() {
                    return implied_by(name, &package.manifest);
                }
                let mut names = keys(&package.manifest, "peerDependencies");
                names.extend(keys(&package.manifest, "optionalDependencies"));
                names
            })
            .filter(|name| self.deps.contains(name))
            .collect();
        found.extend(implied);

        let mut using: Vec<String> = Vec::new();
        for name in found {
            let is_package = !matches!(name.as_str(), "" | "." | "..") && !is_core_module(&name);
            if is_package && !using.contains(&name) {
                using.push(name);
            }
        }
        (using, error)
    }

    /// What is left to find in code, if there is no need to parse all of it.
    fn check_known(&self, path: &Path, parser: Parser) -> Option<Vec<String>> {
        let reads = self.reads.filter(|_| parser.is_code())?;
        let is_in = |files: &HashSet<&str>| path.to_str().is_some_and(|path| files.contains(path));
        if is_in(&reads.skipped) {
            return Some(Vec::new());
        }
        let source = fs::read(path).unwrap_or_default();
        if !reads.text.is_match(&source) {
            return Some(Vec::new());
        }
        is_in(reads.done)
            .then(|| mentions::find_in_code(&String::from_utf8_lossy(&source), self.deps))
    }

    fn check_special(&self, path: &Path, root: &Path) -> Result<Vec<String>, String> {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if self.specials.is_empty() || !special::is_candidate(&name) {
            return Ok(Vec::new());
        }
        let source = fs::read(path).map_err(|error| describe_io_error(&error, "open", path))?;
        let source = String::from_utf8_lossy(&source);
        let manifest = if name == "package.json" {
            let manifest = serde_json::from_str::<Value>(source.trim_start_matches('\u{feff}'))
                .map_err(|error| format!("SyntaxError: {error}\n    at {}", path.display()))?;
            Some(manifest)
        } else {
            None
        };
        let file = special::File {
            path,
            name: &name,
            root,
            source: &source,
            manifest: manifest.as_ref(),
            scripts: &special::scripts(&name, &source, manifest.as_ref()),
            deps: self.deps,
            packages: self.packages,
        };
        Ok(self
            .specials
            .iter()
            .flat_map(|special| special(&file))
            .collect())
    }
}

/// Which parsers to use for a file.
enum ParserMap {
    Default,
    Globs(Vec<(GlobMatcher, Vec<Parser>)>),
}

impl ParserMap {
    fn new(options: &Options) -> Result<Self, String> {
        let Some(parsers) = &options.parsers else {
            return Ok(Self::Default);
        };
        let globs = parsers.iter().map(|(glob, names)| {
            let parsers = names.iter().filter_map(|name| Parser::from_name(name));
            Ok((compile_glob(glob)?, parsers.collect()))
        });
        globs.collect::<Result<_, String>>().map(Self::Globs)
    }

    fn get(&self, path: &Path) -> Vec<Parser> {
        match self {
            Self::Default => Parser::defaults_for(path),
            Self::Globs(globs) => globs
                .iter()
                .filter(|(glob, _)| glob.is_match(path))
                .flat_map(|(_, parsers)| parsers.iter().copied())
                .collect(),
        }
    }
}

/// Package name patterns. Later ones win, and `!` excludes.
struct Patterns(Vec<(bool, GlobMatcher)>);

impl Patterns {
    fn new(patterns: &[String]) -> Result<Self, String> {
        let patterns = patterns.iter().filter(|pattern| !pattern.is_empty());
        let compiled = patterns.map(|pattern| match pattern.strip_prefix('!') {
            Some(pattern) => Ok((false, compile_glob(pattern)?)),
            None => Ok((true, compile_glob(pattern)?)),
        });
        compiled.collect::<Result<_, String>>().map(Self)
    }

    fn matches(&self, name: &str) -> bool {
        let last = self.0.iter().rev().find(|(_, glob)| glob.is_match(name));
        last.is_some_and(|(is_included, _)| *is_included)
    }
}

fn compile_glob(glob: &str) -> Result<GlobMatcher, String> {
    GlobBuilder::new(glob)
        .literal_separator(true)
        .build()
        .map(|glob| glob.compile_matcher())
        .map_err(|error| format!("Invalid pattern: {error}"))
}

const DEFAULT_IGNORES: &[&str] = &[
    ".git",
    ".svn",
    ".hg",
    ".idea",
    "node_modules",
    "bower_components",
    "*.png",
    "*.gif",
    "*.jpg",
    "*.jpeg",
    "*.svg",
    "*.woff",
    "*.woff2",
    "*.eot",
    "*.ttf",
    "*.zip",
    "*.gz",
    "*.mp4",
];

pub fn build_ignorer(root: &Path, options: &Options) -> Result<Gitignore, String> {
    let mut builder = GitignoreBuilder::new(root);
    let fail = |error: ignore::Error| format!("Invalid ignore pattern: {error}");
    builder.case_insensitive(true).map_err(fail)?;
    let patterns = options.ignore_patterns.iter().map(String::as_str);
    for pattern in DEFAULT_IGNORES.iter().copied().chain(patterns) {
        builder.add_line(None, pattern).map_err(fail)?;
    }
    let file = match &options.ignore_path {
        Some(path) => Some(root.join(path)),
        None => [".depcheckignore", ".gitignore"]
            .iter()
            .map(|name| root.join(name))
            .find(|path| path.exists()),
    };
    if let Some(source) = file.and_then(|file| fs::read_to_string(file).ok()) {
        // Skip lines that aren't valid patterns, like Git does.
        for line in source.lines() {
            let _ = builder.add_line(None, line);
        }
    }
    builder.build().map_err(fail)
}

/// Lists the files below `dir`, sorted. Follows symbolic links, and leaves out
/// directories that are packages of their own, which go to `nested`.
fn walk(
    dir: &Path,
    ignorer: &Gitignore,
    files: &mut Vec<PathBuf>,
    nested: &mut Vec<PathBuf>,
    errors: &mut Map<String, Value>,
) {
    let mut fail = |path: &Path, operation, error| {
        let message = describe_io_error(&error, operation, path);
        errors.insert(path.to_string_lossy().into_owned(), message.into());
    };
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => return fail(dir, "scandir", error),
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(fs::DirEntry::file_name);

    let mut dirs = Vec::new();
    for entry in entries {
        let path = entry.path();
        let Ok(mut file_type) = entry.file_type() else {
            continue;
        };
        let is_link = file_type.is_symlink();
        if is_link {
            file_type = match fs::metadata(&path) {
                Ok(metadata) => metadata.file_type(),
                Err(error) => {
                    if !ignorer.matched(&path, false).is_ignore() {
                        fail(&path, "stat", error);
                    }
                    continue;
                }
            };
        }
        if ignorer.matched(&path, file_type.is_dir()).is_ignore() {
            continue;
        }
        if file_type.is_file() {
            files.push(path);
        } else if file_type.is_dir() {
            if read_json(&path.join("package.json")).is_ok() {
                nested.push(path);
                continue;
            }
            // A link to a directory above it would never end.
            let is_loop = is_link
                && fs::canonicalize(&path).is_ok_and(|target| {
                    fs::canonicalize(dir).is_ok_and(|dir| dir.starts_with(target))
                });
            if !is_loop {
                dirs.push(path);
            }
        }
    }
    for dir in dirs {
        walk(&dir, ignorer, files, nested, errors);
    }
}
