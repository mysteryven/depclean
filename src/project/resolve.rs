//! Finds the file that a specifier means.

use std::{
    borrow::Cow,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, RwLock},
};

use oxc_resolver::{ResolveOptions, Resolver as OxcResolver, TsconfigDiscovery};
use serde_json::Value;

use super::{
    config::EXTENSIONS,
    gitignore::GitIgnore,
    path::{dirname, extension, is_declaration, is_in_node_modules, join, relative, to_text},
    tsconfig::{self, SourceMap},
};
use crate::package::{is_core_module, read_json};

/// What a workspace adds to the resolution of its files.
pub struct Scope {
    pub dir: String,
    pub package: Option<String>,
    /// Other names that this workspace has for packages: `"alias": "workspace:name@*"`.
    pub aliases: HashMap<String, String>,
    pub exports: Value,
    pub imports: Value,
    pub paths: Aliases,
    pub root_dirs: Vec<String>,
    pub source_maps: Vec<SourceMap>,
}

impl Scope {
    /// The file that a target such as `./lib/*.js` stands for.
    fn path_of(&self, target: &str, rest: Option<&str>) -> Option<String> {
        let is_valid = |path: &str| {
            let mut parts = path.split(['/', '\\']);
            !parts.any(|part| matches!(part, "." | ".." | "node_modules"))
        };
        let is_filled = !target.contains('*') || rest.is_some_and(is_valid);
        (is_valid(target.strip_prefix("./")?) && is_filled)
            .then(|| join(&self.dir, &target.replace('*', rest.unwrap_or_default())))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// A file of the project.
    File(String),
    /// Only has types, so just imports of types can use it.
    Declaration(String),
    Package {
        name: String,
        is_installed: bool,
    },
    /// Built in, or made by a tool.
    Elsewhere,
    Missing,
}

/// A subpath of `exports` or `imports` that a file uses.
pub struct Subpath {
    /// Where the package is.
    pub dir: String,
    pub key: String,
    /// The files of all conditions.
    pub files: Vec<String>,
}

pub struct Resolver {
    main: OxcResolver,
    /// For files whose `tsconfig.json` can't be read, e.g. because it extends one of
    /// a package that isn't installed. `main` would read that again for each file.
    plain: OxcResolver,
    /// Whether a directory has files for `plain`.
    is_plain: RwLock<HashMap<PathBuf, bool>>,
    /// For packages that only have a `browser` condition.
    browser: OxcResolver,
    /// The deepest one comes first.
    scopes: Vec<Scope>,
    /// The extensions of files that have a compiler.
    compiled: Vec<String>,
    pub git: GitIgnore,
    /// The aliases in the closest `tsconfig.json` of directories.
    aliases: Mutex<HashMap<String, Arc<Aliases>>>,
}

type Aliases = Vec<(String, Vec<String>)>;

impl Resolver {
    pub fn new(mut scopes: Vec<Scope>, compiled: &[&str]) -> Self {
        scopes.sort_by_key(|scope| std::cmp::Reverse(scope.dir.len()));
        let texts = |items: &[&str]| items.iter().map(ToString::to_string).collect::<Vec<_>>();
        let options = |condition: &str, tsconfig| {
            let others = [".d.ts", ".d.mts", ".d.cts", ".json", ".jsonc"];
            ResolveOptions {
                extensions: texts(&[EXTENSIONS, compiled, &others].concat()),
                extension_alias: ALIASES
                    .iter()
                    .map(|(extension, others)| (extension.to_string(), texts(others)))
                    .collect(),
                condition_names: texts(&["require", "import", condition, "default"]),
                node_path: false,
                tsconfig,
                ..ResolveOptions::default()
            }
        };
        Self {
            main: OxcResolver::new(options("node", Some(TsconfigDiscovery::Auto))),
            plain: OxcResolver::new(options("node", None)),
            is_plain: RwLock::default(),
            browser: OxcResolver::new(options("browser", None)),
            scopes,
            compiled: texts(compiled),
            git: GitIgnore::default(),
            aliases: Mutex::default(),
        }
    }

    /// Adds a name that stands for paths in the workspace at `dir`.
    pub fn add_alias(&mut self, dir: &str, alias: String, targets: Vec<String>) {
        if let Some(scope) = self.scopes.iter_mut().find(|scope| scope.dir == dir) {
            scope.paths.push((alias, targets));
        }
    }

    fn is_compiled(&self, path: &str) -> bool {
        self.compiled.iter().any(|other| other == extension(path))
    }

    pub fn scope(&self, path: &str) -> Option<&Scope> {
        let mut scopes = self.scopes.iter();
        scopes.find(|scope| relative(&scope.dir, path).is_some())
    }

    pub fn resolve(&self, original: &str, file: &str) -> Target {
        let specifier = clean(original);
        if is_core_module(specifier) {
            return Target::Elsewhere;
        }
        let mut declaration = None;
        let found = self
            .locate(specifier, file)
            .or_else(|| self.find_alias(specifier, file))
            .or_else(|| self.find_closest_alias(specifier, file))
            .or_else(|| self.find_in_root_dirs(specifier, file))
            .map(|path| match self.is_compiled(&path) {
                true => path,
                false => self.source_of(&path).unwrap_or(path),
            })
            .or_else(|| self.find_in_workspace(specifier, file, &mut declaration))
            .or_else(|| {
                let path = join(dirname(file), specifier);
                Path::new(&path).exists().then_some(path)
            });
        match found {
            Some(path) if is_in_node_modules(&path) => match self.owner(specifier, file, &path) {
                name if is_package(&name) => Target::Package {
                    name,
                    is_installed: true,
                },
                _ => Target::Elsewhere,
            },
            Some(path) => Target::File(path),
            None if declaration.is_some() => Target::Declaration(declaration.unwrap_or_default()),
            None if original.contains("://") || has_protocol(original) => Target::Elsewhere,
            None if is_package(specifier) => {
                // `icons:home` is about the package `icons`.
                let name = package_of(specifier).unwrap_or(specifier);
                let name = name.split(':').next().unwrap_or(name);
                Target::Package {
                    name: name.to_string(),
                    is_installed: false,
                }
            }
            None if is_foreign(specifier) => Target::Elsewhere,
            None => Target::Missing,
        }
    }

    /// The file that a specifier leads to, without its source.
    pub fn locate(&self, specifier: &str, file: &str) -> Option<String> {
        let dir = Path::new(file).parent()?;
        let main = match self.is_plain(dir) {
            true => &self.plain,
            false => &self.main,
        };
        let found = main.resolve_file(file, specifier);
        let found = found.or_else(|_| self.browser.resolve_file(file, specifier));
        found.ok().map(|found| to_text(found.path()))
    }

    fn is_plain(&self, dir: &Path) -> bool {
        if let Some(is_plain) = self.is_plain.read().unwrap().get(dir) {
            return *is_plain;
        }
        let is_plain = match dir.join("tsconfig.json").is_file() {
            true => self.main.find_tsconfig(dir.join("index.ts")).is_err(),
            false => dir.parent().is_some_and(|dir| self.is_plain(dir)),
        };
        let mut known = self.is_plain.write().unwrap();
        known.insert(dir.to_path_buf(), is_plain);
        is_plain
    }

    /// The package that a file in `node_modules` belongs to, by the name that the
    /// project knows it by.
    fn owner(&self, specifier: &str, file: &str, found: &str) -> String {
        let name = installed_name(found);
        let given = match is_in_node_modules(specifier) {
            true => installed_name(specifier),
            false => package_of(specifier).unwrap_or_default().to_string(),
        };
        if given == name || given.is_empty() {
            return name;
        }
        let mut dirs = Path::new(file).ancestors().skip(1);
        let own = dirs.find_map(|dir| {
            let dir = dir.join("node_modules").join(&given);
            dir.join("package.json").is_file().then_some(dir)
        });
        let own = own.and_then(|dir| dir.canonicalize().ok());
        match own {
            Some(dir) if Path::new(found).starts_with(&dir) => given,
            _ => name,
        }
    }

    fn find_alias(&self, specifier: &str, file: &str) -> Option<String> {
        let scopes = self.scopes.iter();
        let mut scopes = scopes.filter(|scope| relative(&scope.dir, file).is_some());
        scopes.find_map(|scope| self.follow(&scope.paths, specifier, file))
    }

    fn follow(&self, aliases: &Aliases, specifier: &str, file: &str) -> Option<String> {
        aliases.iter().find_map(|(alias, targets)| {
            let rest = match alias.split_once('*') {
                Some((prefix, _)) => specifier.strip_prefix(prefix)?,
                None if alias == specifier => "",
                None => return None,
            };
            // The resolver takes a plain `#` for the end of the path.
            let rest = rest.replace('#', "\0#");
            let mut targets = targets.iter();
            targets.find_map(|target| self.locate(&target.replacen('*', &rest, 1), file))
        })
    }

    /// The resolver ignores a `tsconfig.json` that extends one of a package that
    /// isn't installed.
    fn find_closest_alias(&self, specifier: &str, file: &str) -> Option<String> {
        if specifier.starts_with(['.', '/']) {
            return None;
        }
        let dir = dirname(file);
        let known = self.aliases.lock().unwrap().get(dir).cloned();
        let aliases = known.unwrap_or_else(|| {
            let mut dirs = Path::new(dir).ancestors().map(to_text);
            let dirs = dirs.by_ref().take_while(|dir| self.scope(dir).is_some());
            let mut configs = dirs.filter(|dir| Path::new(&join(dir, "tsconfig.json")).is_file());
            let config = configs.next().and_then(|dir| tsconfig::read(&dir));
            let aliases = Arc::new(config.map_or(Vec::new(), |config| config.paths));
            let mut known = self.aliases.lock().unwrap();
            known.insert(dir.to_string(), aliases.clone());
            aliases
        });
        self.follow(&aliases, specifier, file)
    }

    /// Generated types can be in a directory that TypeScript merges with the code.
    fn find_in_root_dirs(&self, specifier: &str, file: &str) -> Option<String> {
        let dirs = &self
            .scope(file)
            .filter(|_| specifier.starts_with('.'))?
            .root_dirs;
        let path = join(dirname(file), specifier);
        let around = dirs.iter().filter_map(|dir| relative(dir, &path));
        let path = around.min_by_key(|path| path.len())?;
        dirs.iter()
            .find_map(|dir| self.locate(&join(dir, path), file))
    }

    /// The patterns that an alias at the start of one stands for. The longest
    /// alias of the closest workspace counts.
    pub fn expand(&self, pattern: &str, dir: &str) -> Vec<String> {
        let mut scopes = self.scopes.iter();
        let found = scopes.by_ref().find_map(|scope| {
            relative(&scope.dir, dir)?;
            let matches = scope.paths.iter().filter_map(|(alias, targets)| {
                let prefix = alias.split('*').next().unwrap_or(alias);
                let rest = pattern.strip_prefix(prefix)?;
                let is_match = alias.contains('*') || rest.is_empty() || rest.starts_with('/');
                is_match.then_some((prefix.len(), rest, targets))
            });
            // The first one of those that are equally long
            matches.rev().max_by_key(|(length, _, _)| *length)
        });
        let Some((_, rest, targets)) = found else {
            return vec![pattern.to_string()];
        };
        let targets = targets.iter().map(|target| match target.contains('*') {
            true => target.replacen('*', rest, 1),
            false => format!("{target}{rest}"),
        });
        targets.collect()
    }

    /// The file that the output at `path` is made from.
    pub fn source_of(&self, path: &str) -> Option<String> {
        let is_source = [".ts", ".tsx", ".mts", ".cts"].contains(&extension(path));
        if is_source && !is_declaration(path) {
            return None;
        }
        self.scope(path)?.source_maps.iter().find_map(|map| {
            let rest = relative(&map.out_dir, path)?;
            let is_same = map.src_dir == map.out_dir;
            if is_same && !is_declaration(path) && Path::new(path).is_file() {
                return None;
            }
            let base = join(&map.src_dir, without_extension(rest));
            let mut files = EXTENSIONS
                .iter()
                .copied()
                .chain(self.compiled.iter().map(String::as_str))
                .map(|extension| format!("{base}{extension}"));
            files.find(|file| file != path && Path::new(file).is_file())
        })
    }

    fn find_subpath<'a>(
        &'a self,
        specifier: &'a str,
        file: &str,
    ) -> Option<(&'a Scope, Subpaths<'a>)> {
        if specifier.starts_with('#') {
            let scope = self.scope(file)?;
            return Some((scope, find_export(&scope.imports, specifier.into())?));
        }
        let name = package_of(specifier)?;
        let find = |name: &str| {
            let mut scopes = self.scopes.iter();
            scopes.find(|scope| scope.package.as_deref() == Some(name))
        };
        let scope = find(name).or_else(|| {
            let scopes = self.scopes.iter();
            let mut scopes = scopes.filter(|scope| relative(&scope.dir, file).is_some());
            find(scopes.find_map(|scope| scope.aliases.get(name))?)
        })?;
        let key = format!(".{}", &specifier[name.len()..]);
        Some((scope, find_export(&scope.exports, key.into())?))
    }

    /// Finds the subpath that an import of a workspace uses.
    pub fn subpath(&self, specifier: &str, file: &str, imported: Option<&str>) -> Option<Subpath> {
        let specifier = clean(specifier);
        if specifier.starts_with(['.', '/']) {
            return None;
        }
        let (scope, found) = self.find_subpath(specifier, file)?;
        let mut targets = Vec::new();
        all_targets(found.target, true, &mut targets);
        let paths = targets.into_iter().filter_map(|target| {
            let path = scope.path_of(target, found.rest.as_deref())?;
            let source = self.source_of(&path);
            source.or_else(|| Path::new(&path).is_file().then_some(path))
        });
        // What a pattern of `imports` leads to is just imported.
        let skipped = imported.filter(|_| found.rest.is_some() && specifier.starts_with('#'));
        Some(Subpath {
            dir: scope.dir.clone(),
            key: found.key.to_string(),
            files: paths
                .filter(|path| Some(path.as_str()) != skipped)
                .collect(),
        })
    }

    /// Workspaces can import each other without being installed, and `imports`
    /// can name output that isn't there.
    fn find_in_workspace(
        &self,
        specifier: &str,
        file: &str,
        declaration: &mut Option<String>,
    ) -> Option<String> {
        let (scope, found) = self.find_subpath(specifier, file)?;
        let target = found.target;
        let to_path = |target: &str| scope.path_of(target, found.rest.as_deref());
        let source = first_target(target).and_then(|target| self.source_of(&to_path(target)?));
        source.or_else(|| {
            let mut targets = Vec::new();
            all_targets(target, false, &mut targets);
            let mut paths = targets.into_iter().filter_map(to_path);
            let found = paths.find(|path| {
                let extension = extension(path);
                let is_module = EXTENSIONS.contains(&extension)
                    || self.is_compiled(path)
                    || extension.starts_with(".json");
                is_module && !is_declaration(path) && Path::new(path).is_file()
            });
            let first = first_target(target).and_then(to_path);
            let is_types = |path: &String| is_declaration(path) && Path::new(path).is_file();
            *declaration = first.filter(is_types);
            found
        })
    }
}

pub fn has_protocol(specifier: &str) -> bool {
    let protocol = specifier.split_once(':').map(|(name, _)| name);
    protocol.is_some_and(|name| matches!(name, "node" | "virtual" | "cloudflare" | "uno"))
}

/// Whether it looks like the name of a package, and not like a path or an alias.
pub fn is_package(specifier: &str) -> bool {
    let mut chars = specifier.chars();
    match (chars.next(), chars.next()) {
        (Some('@'), Some(char)) => char.is_ascii_alphanumeric() || matches!(char, '.' | '_' | '~'),
        (Some(char), next) => char.is_ascii_alphanumeric() && next != Some(':'),
        _ => false,
    }
}

/// The package in the last `node_modules` of a path.
pub fn installed_name(path: &str) -> String {
    let rest = path.rsplit("node_modules/").next().unwrap_or(path);
    let mut parts = rest.split('/');
    let first = parts.next().unwrap_or_default();
    match first {
        // Yarn has `.store/name-hash/package`.
        ".store" => {
            let end = path.len() - rest.len() + first.len();
            let mut parts = rest[first.len()..].split('/').skip(1);
            let dir = format!(
                "{}/{}/package",
                &path[..end],
                parts.next().unwrap_or_default()
            );
            let manifest = read_json(&Path::new(&dir).join("package.json")).unwrap_or_default();
            let name = manifest.get("name").and_then(Value::as_str);
            name.unwrap_or(first).to_string()
        }
        scope if scope.starts_with('@') => {
            format!("{scope}/{}", parts.next().unwrap_or_default())
        }
        name => name.to_string(),
    }
}

/// The name of the package in a specifier such as `a/b` or `a@1`.
pub fn package_of(specifier: &str) -> Option<&str> {
    if !is_package(specifier.strip_prefix('~').unwrap_or(specifier)) {
        return None;
    }
    let start = match specifier.starts_with('@') {
        true => specifier
            .find('/')
            .map_or(specifier.len(), |slash| slash + 1),
        false => 0,
    };
    let end = specifier[start..].find(['/', '@']);
    Some(&specifier[..end.map_or(specifier.len(), |end| start + end)])
}

/// Whether tools load the file, and not a JavaScript runtime.
fn is_foreign(specifier: &str) -> bool {
    const EXTENSIONS: &[&str] = &[
        ".avif", ".css", ".eot", ".gif", ".html", ".ico", ".jpeg", ".jpg", ".json", ".less",
        ".mp3", ".otf", ".png", ".sass", ".scss", ".sh", ".styl", ".stylus", ".svg", ".ttf",
        ".webp", ".woff", ".woff2", ".yaml", ".yml",
    ];
    EXTENSIONS.contains(&extension(specifier))
}

/// What the extension of an import can stand for.
pub const ALIASES: [(&str, &[&str]); 4] = [
    (".js", &[".js", ".ts", ".tsx", ".d.ts"]),
    (".jsx", &[".jsx", ".tsx"]),
    (".mjs", &[".mjs", ".mts", ".d.mts"]),
    (".cjs", &[".cjs", ".cts", ".d.cts"]),
];

pub fn without_extension(path: &str) -> &str {
    let extensions = [".js", ".jsx", ".mjs", ".cjs", ".ts", ".tsx", ".mts", ".cts"];
    let mut stems = extensions.iter().filter_map(|end| path.strip_suffix(end));
    let stem = stems.next().unwrap_or(path);
    match is_declaration(path) {
        true => stem.strip_suffix(".d").unwrap_or(stem),
        false => stem,
    }
}

/// Removes queries and loaders: `!a?b` is `a`.
pub fn clean(specifier: &str) -> &str {
    if specifier.starts_with(['/', ':']) {
        return specifier;
    }
    let specifier = specifier.trim_start_matches(['!', '-']);
    let end = specifier
        .char_indices()
        .find(|(index, char)| matches!(char, '!' | '?') || *char == '#' && *index > 0);
    &specifier[..end.map_or(specifier.len(), |(index, _)| index)]
}

pub struct Subpaths<'a> {
    pub target: &'a Value,
    /// The key in `exports` or `imports`.
    key: &'a str,
    /// What its `*` stands for.
    pub rest: Option<String>,
}

pub fn find_export<'a>(exports: &'a Value, key: Cow<'a, str>) -> Option<Subpaths<'a>> {
    let map = exports.as_object();
    let Some(map) = map.filter(|map| map.keys().any(|key| key.starts_with(['.', '#']))) else {
        return (key == "." && !exports.is_null()).then_some(Subpaths {
            target: exports,
            key: ".",
            rest: None,
        });
    };
    if let Some((key, target)) = map.get_key_value(&*key) {
        return Some(Subpaths {
            target,
            key,
            rest: None,
        });
    }
    let matches = map.iter().filter_map(|(pattern, target)| {
        let (prefix, suffix) = pattern.split_once('*')?;
        let rest = key.strip_prefix(prefix)?.strip_suffix(suffix)?;
        let found = Subpaths {
            target,
            key: pattern,
            rest: Some(rest.to_string()),
        };
        Some(((prefix.len(), pattern.len()), found))
    });
    let longest = matches.max_by_key(|(length, _)| *length);
    longest.map(|(_, found)| found)
}

/// The target that Node.js would take, more or less.
pub fn first_target(target: &Value) -> Option<&str> {
    match target {
        Value::String(target) => Some(target),
        Value::Array(targets) => targets.iter().find_map(first_target),
        Value::Object(conditions) => {
            let is_usual =
                |key: &String| matches!(key.as_str(), "default" | "node" | "import" | "require");
            let usual = conditions.iter().filter(|(key, _)| is_usual(key));
            let mut targets = usual.chain(conditions).map(|(_, target)| target);
            targets.find_map(first_target)
        }
        _ => None,
    }
}

/// The targets of all conditions.
fn all_targets<'v>(target: &'v Value, has_types: bool, found: &mut Vec<&'v str>) {
    match target {
        Value::String(target) => found.push(target),
        Value::Array(targets) => targets
            .iter()
            .for_each(|target| all_targets(target, has_types, found)),
        Value::Object(conditions) => {
            let conditions = conditions
                .iter()
                .filter(|(name, _)| has_types || *name != "types");
            conditions.for_each(|(_, target)| all_targets(target, has_types, found));
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn cleans() {
        assert_eq!(clean("!!raw!./a"), "raw");
        assert_eq!(clean("./a?raw"), "./a");
        assert_eq!(clean("#a#b"), "#a");
    }

    #[test]
    fn knows_packages() {
        assert!(["a", "@a/b", "@a", "a/b.js"]
            .iter()
            .all(|name| is_package(name)));
        assert!(!["@/a", "~/a", "./a", "#a", "c:/a"]
            .iter()
            .any(|name| is_package(name)));
    }

    #[test]
    fn names_installed_packages() {
        let names = [
            ("/a/node_modules/b/c.js", "b"),
            ("/a/node_modules/.pnpm/b@1/node_modules/@b/c/d.js", "@b/c"),
        ];
        for (path, name) in names {
            assert_eq!(installed_name(path), name);
        }
    }

    #[test]
    fn finds_exports() {
        let exports =
            json!({ ".": "./a.js", "./*": "./lib/*.js", "./x/*": { "import": "./x/*.js" } });
        let find = |key: &'static str| {
            let found = find_export(&exports, key.into())?;
            Some((first_target(found.target)?, found.key, found.rest))
        };
        let rest = |rest: &str| Some(rest.to_string());
        assert_eq!(find("./b"), Some(("./lib/*.js", "./*", rest("b"))));
        assert_eq!(find("./x/b"), Some(("./x/*.js", "./x/*", rest("b"))));
        assert_eq!(find("."), Some(("./a.js", ".", None)));
        let exports = json!("./a.js");
        assert!(find_export(&exports, ".".into()).is_some());
        assert!(find_export(&exports, "./b".into()).is_none());
    }

    #[test]
    fn removes_extensions() {
        assert_eq!(without_extension("a/b.d.ts"), "a/b");
        assert_eq!(without_extension("a/b.test.js"), "a/b.test");
        assert_eq!(without_extension("a/b.css"), "a/b.css");
    }
}
