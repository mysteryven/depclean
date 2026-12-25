//! Finds the file that a specifier means.

use std::path::Path;

use oxc_resolver::{ResolveOptions, Resolver as OxcResolver, TsconfigDiscovery};
use serde_json::Value;

use super::{
    config::EXTENSIONS,
    path::{dirname, extension, is_declaration, is_in_node_modules, join, relative, to_text},
    tsconfig::SourceMap,
};
use crate::package::{is_core_module, package_name};

/// What a workspace adds to the resolution of its files.
pub struct Scope {
    pub dir: String,
    pub package: Option<String>,
    pub exports: Value,
    pub imports: Value,
    pub paths: Vec<(String, Vec<String>)>,
    pub source_maps: Vec<SourceMap>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// A file of the project.
    File(String),
    /// Only has types, so just imports of types can use it.
    Declaration(String),
    /// In a package, built in, or made by a tool.
    Elsewhere,
    Missing,
}

pub struct Resolver {
    main: OxcResolver,
    /// For packages that only have a `browser` condition.
    browser: OxcResolver,
    /// The deepest one comes first.
    scopes: Vec<Scope>,
}

impl Resolver {
    pub fn new(mut scopes: Vec<Scope>) -> Self {
        scopes.sort_by_key(|scope| std::cmp::Reverse(scope.dir.len()));
        let texts = |items: &[&str]| items.iter().map(ToString::to_string).collect::<Vec<_>>();
        let options = |condition: &str, tsconfig| {
            let others = [".d.ts", ".d.mts", ".d.cts", ".json", ".jsonc"];
            ResolveOptions {
                extensions: texts(&[EXTENSIONS, &others].concat()),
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
            browser: OxcResolver::new(options("browser", None)),
            scopes,
        }
    }

    fn scope(&self, path: &str) -> Option<&Scope> {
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
            .find(specifier, file)
            .or_else(|| self.find_alias(specifier, file))
            .map(|path| self.source_of(&path).unwrap_or(path))
            .or_else(|| self.find_in_workspace(specifier, file, &mut declaration))
            .or_else(|| {
                let path = join(dirname(file), specifier);
                Path::new(&path).exists().then_some(path)
            });
        match found {
            Some(path) if is_in_node_modules(&path) => Target::Elsewhere,
            Some(path) => Target::File(path),
            None if declaration.is_some() => Target::Declaration(declaration.unwrap_or_default()),
            None if original.starts_with("http") || has_protocol(original) => Target::Elsewhere,
            None if is_package(specifier) => Target::Elsewhere,
            None if is_foreign(specifier) => Target::Elsewhere,
            None => Target::Missing,
        }
    }

    fn find(&self, specifier: &str, file: &str) -> Option<String> {
        let found = self.main.resolve_file(file, specifier);
        let found = found.or_else(|_| self.browser.resolve_file(file, specifier));
        found.ok().map(|found| to_text(found.path()))
    }

    fn find_alias(&self, specifier: &str, file: &str) -> Option<String> {
        let scopes = self.scopes.iter();
        let mut scopes = scopes.filter(|scope| relative(&scope.dir, file).is_some());
        scopes.find_map(|scope| {
            scope.paths.iter().find_map(|(alias, targets)| {
                let rest = match alias.split_once('*') {
                    Some((prefix, _)) => specifier.strip_prefix(prefix)?,
                    None if alias == specifier => "",
                    None => return None,
                };
                let mut targets = targets.iter();
                targets.find_map(|target| self.find(&target.replacen('*', rest, 1), file))
            })
        })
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
                .map(|extension| format!("{base}{extension}"));
            files.find(|file| file != path && Path::new(file).is_file())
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
        let (scope, map, key);
        if specifier.starts_with('#') {
            scope = self.scope(file)?;
            (map, key) = (&scope.imports, specifier.to_string());
        } else {
            let name = package_name(specifier)?;
            let mut scopes = self.scopes.iter();
            scope = scopes.find(|scope| scope.package.as_ref() == Some(&name))?;
            (map, key) = (&scope.exports, format!(".{}", &specifier[name.len()..]));
        }
        let (target, rest) = find_export(map, &key)?;
        if rest.split('/').any(|part| part == "..") {
            return None;
        }
        let to_path = |target: &str| join(&scope.dir, &target.replace('*', rest));
        let source = first_target(target).and_then(|target| self.source_of(&to_path(target)));
        source.or_else(|| {
            let mut targets = Vec::new();
            all_targets(target, &mut targets);
            let mut paths = targets.into_iter().map(to_path);
            let found = paths.find(|path| {
                let extension = extension(path);
                let is_module = EXTENSIONS.contains(&extension) || extension.starts_with(".json");
                is_module && !is_declaration(path) && Path::new(path).is_file()
            });
            let first = first_target(target).map(to_path);
            let is_types = |path: &String| is_declaration(path) && Path::new(path).is_file();
            *declaration = first.filter(is_types);
            found
        })
    }
}

fn has_protocol(specifier: &str) -> bool {
    let protocol = specifier.split_once(':').map(|(name, _)| name);
    protocol.is_some_and(|name| matches!(name, "node" | "virtual" | "cloudflare" | "uno"))
}

/// Whether it looks like the name of a package, and not like a path or an alias.
fn is_package(specifier: &str) -> bool {
    let mut chars = specifier.chars();
    match (chars.next(), chars.next()) {
        (Some('@'), Some(char)) => char.is_ascii_alphanumeric() || matches!(char, '.' | '_' | '~'),
        (Some(char), next) => char.is_ascii_alphanumeric() && next != Some(':'),
        _ => false,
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
fn clean(specifier: &str) -> &str {
    if specifier.starts_with(['/', ':']) {
        return specifier;
    }
    let specifier = specifier.trim_start_matches(['!', '-']);
    let end = specifier
        .char_indices()
        .find(|(index, char)| matches!(char, '!' | '?') || *char == '#' && *index > 0);
    &specifier[..end.map_or(specifier.len(), |(index, _)| index)]
}

/// Finds the target of `key` in `exports`, and what its `*` stands for.
fn find_export<'a>(exports: &'a Value, key: &'a str) -> Option<(&'a Value, &'a str)> {
    let map = exports.as_object();
    let Some(map) = map.filter(|map| map.keys().any(|key| key.starts_with(['.', '#']))) else {
        return (key == "." && !exports.is_null()).then_some((exports, ""));
    };
    if let Some(target) = map.get(key) {
        return Some((target, ""));
    }
    let matches = map.iter().filter_map(|(pattern, target)| {
        let (prefix, suffix) = pattern.split_once('*')?;
        let rest = key.strip_prefix(prefix)?.strip_suffix(suffix)?;
        Some((prefix.len(), (target, rest)))
    });
    matches
        .max_by_key(|(length, _)| *length)
        .map(|found| found.1)
}

fn first_target(target: &Value) -> Option<&str> {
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

/// The targets of all conditions, except for types.
fn all_targets<'v>(target: &'v Value, found: &mut Vec<&'v str>) {
    match target {
        Value::String(target) => found.push(target),
        Value::Array(targets) => targets.iter().for_each(|target| all_targets(target, found)),
        Value::Object(conditions) => {
            let conditions = conditions.iter().filter(|(name, _)| *name != "types");
            conditions.for_each(|(_, target)| all_targets(target, found));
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
    fn finds_exports() {
        let exports =
            json!({ ".": "./a.js", "./*": "./lib/*.js", "./x/*": { "import": "./x/*.js" } });
        assert_eq!(
            find_export(&exports, "./b"),
            Some((&json!("./lib/*.js"), "b"))
        );
        let (target, rest) = find_export(&exports, "./x/b").unwrap();
        assert_eq!((first_target(target), rest), (Some("./x/*.js"), "b"));
        assert_eq!(
            find_export(&json!("./a.js"), "."),
            Some((&json!("./a.js"), ""))
        );
        assert_eq!(find_export(&json!("./a.js"), "./b"), None);
    }

    #[test]
    fn removes_extensions() {
        assert_eq!(without_extension("a/b.d.ts"), "a/b");
        assert_eq!(without_extension("a/b.test.js"), "a/b.test");
        assert_eq!(without_extension("a/b.css"), "a/b.css");
    }
}
