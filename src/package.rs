//! Package names, manifests and installed packages.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use serde_json::Value;

use crate::{lockfile::Locked, mentions::languages_of};

/// These work with any compiler of styles, which is only of use if there is something
/// to compile.
const BUNDLERS: &[&str] = &["@angular-devkit/build-angular", "@angular/build", "vite"];

/// The peer dependencies that using a package uses too.
pub fn peers_of(package: &str, manifest: &Value) -> Vec<String> {
    let mut names = keys(manifest, "peerDependencies");
    if BUNDLERS.contains(&package) {
        names.retain(|name| languages_of(name).next().is_none());
    }
    names
}

/// Those, and the optional dependencies.
pub fn implied_by(package: &str, manifest: &Value) -> Vec<String> {
    let mut names = peers_of(package, manifest);
    names.extend(keys(manifest, "optionalDependencies"));
    names
}

/// The package a specifier belongs to: `a/b` is `a`, and `@a/b/c` is `@a/b`.
/// Relative paths give `.` or `..`.
pub fn package_name(specifier: &str) -> Option<String> {
    let mut parts = specifier.split('/');
    let first = parts.next().filter(|part| !part.is_empty())?;
    if !first.starts_with('@') {
        return Some(first.to_string());
    }
    let name = parts.find(|part| !part.is_empty())?;
    (first.len() > 1).then(|| format!("{first}/{name}"))
}

/// The DefinitelyTyped package for a package.
pub fn types_package(name: &str) -> String {
    if is_core_module(name) {
        return "@types/node".to_string();
    }
    match name.strip_prefix('@').and_then(|name| name.split_once('/')) {
        Some((scope, name)) => format!("@types/{scope}__{name}"),
        None => format!("@types/{name}"),
    }
}

/// Whether current versions of Node.js have the module built in.
pub fn is_core_module(name: &str) -> bool {
    const PREFIX_ONLY: &[&str] = &["sea", "sqlite", "test", "test/reporters"];
    const MODULES: &[&str] = &[
        "_http_agent",
        "_http_client",
        "_http_common",
        "_http_incoming",
        "_http_outgoing",
        "_http_server",
        "_stream_duplex",
        "_stream_passthrough",
        "_stream_readable",
        "_stream_transform",
        "_stream_wrap",
        "_stream_writable",
        "_tls_common",
        "_tls_wrap",
        "assert",
        "assert/strict",
        "async_hooks",
        "buffer",
        "child_process",
        "cluster",
        "console",
        "constants",
        "crypto",
        "dgram",
        "diagnostics_channel",
        "dns",
        "dns/promises",
        "domain",
        "events",
        "fs",
        "fs/promises",
        "http",
        "http2",
        "https",
        "inspector",
        "inspector/promises",
        "module",
        "net",
        "os",
        "path",
        "path/posix",
        "path/win32",
        "perf_hooks",
        "process",
        "punycode",
        "querystring",
        "readline",
        "readline/promises",
        "repl",
        "stream",
        "stream/consumers",
        "stream/promises",
        "stream/web",
        "string_decoder",
        "sys",
        "timers",
        "timers/promises",
        "tls",
        "trace_events",
        "tty",
        "url",
        "util",
        "util/types",
        "v8",
        "vm",
        "wasi",
        "worker_threads",
        "zlib",
    ];
    match name.strip_prefix("node:") {
        Some(name) => PREFIX_ONLY.contains(&name) || MODULES.contains(&name),
        None => MODULES.contains(&name),
    }
}

/// The keys of an object such as `dependencies`.
pub fn keys(manifest: &Value, property: &str) -> Vec<String> {
    match manifest.get(property) {
        Some(Value::Object(map)) => map.keys().cloned().collect(),
        _ => Vec::new(),
    }
}

pub fn read_json(path: &Path) -> Result<Value, String> {
    let text = fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|error| format!("{}: {error}", path.display()))
}

/// A package found in `node_modules`.
pub struct Installed {
    pub dir: PathBuf,
    pub manifest: Arc<Value>,
}

/// Looks up installed packages, and remembers the result.
#[derive(Default)]
pub struct Packages {
    /// By the directory to look from, and the name.
    cache: Mutex<HashMap<(PathBuf, String), Lookup>>,
    /// The manifests by their directory.
    manifests: Mutex<HashMap<PathBuf, Option<Arc<Value>>>>,
    /// Whether a directory has a `node_modules`. Most of them don't.
    has_modules: Mutex<HashMap<PathBuf, bool>>,
    /// What the lockfile says about packages that aren't installed.
    locked: Arc<Locked>,
}

type Lookup = Option<Arc<Installed>>;

impl Packages {
    pub fn new(locked: Arc<Locked>) -> Self {
        Self {
            locked,
            ..Self::default()
        }
    }

    /// Finds the package the way Node.js does, from `dir` upwards.
    pub fn find(&self, name: &str, dir: &Path) -> Lookup {
        let key = (dir.to_path_buf(), name.to_string());
        if let Some(found) = self.cache.lock().unwrap().get(&key) {
            return found.clone();
        }
        let found = self.find_installed(name, dir).map(Arc::new);
        self.cache.lock().unwrap().insert(key, found.clone());
        found
    }

    pub fn has_bin(&self, name: &str, dir: &Path) -> bool {
        self.find(name, dir)
            .is_some_and(|package| package.manifest.get("bin").is_some())
    }

    fn find_installed(&self, name: &str, dir: &Path) -> Option<Installed> {
        // A relative import belongs to the project itself. Like depcheck, this makes
        // its own peer dependencies count as used.
        if matches!(name, "." | "..") {
            let dir = dir.join(name);
            let manifest = self.manifest(&dir)?;
            return Some(Installed { dir, manifest });
        }
        if name.is_empty() || name.starts_with(['.', '/']) {
            return None;
        }
        // Packages with `exports` can import themselves by name.
        let mut dirs = dir.ancestors();
        let own = dirs.find_map(|dir| Some((dir, self.manifest(dir)?)));
        if let Some((dir, manifest)) = own {
            let is_self = manifest.get("name").and_then(Value::as_str) == Some(name);
            if is_self && manifest.get("exports").is_some() {
                let dir = dir.to_path_buf();
                return Some(Installed { dir, manifest });
            }
        }
        let mut dirs = dir.ancestors().filter(|dir| self.has_modules(dir));
        let found = dirs.find_map(|dir| {
            let dir = dir.join("node_modules").join(name);
            let manifest = self.manifest(&dir)?;
            Some(Installed { dir, manifest })
        });
        found.or_else(|| {
            let manifest = self.locked.get(name)?.clone();
            let dir = dir.join("node_modules").join(name);
            Some(Installed { dir, manifest })
        })
    }

    fn manifest(&self, dir: &Path) -> Option<Arc<Value>> {
        if let Some(found) = self.manifests.lock().unwrap().get(dir) {
            return found.clone();
        }
        let found = read_json(&dir.join("package.json")).ok().map(Arc::new);
        let mut manifests = self.manifests.lock().unwrap();
        manifests.insert(dir.to_path_buf(), found.clone());
        found
    }

    fn has_modules(&self, dir: &Path) -> bool {
        if let Some(found) = self.has_modules.lock().unwrap().get(dir) {
            return *found;
        }
        let found = dir.join("node_modules").is_dir();
        let mut known = self.has_modules.lock().unwrap();
        known.insert(dir.to_path_buf(), found);
        found
    }
}

/// Replaces a `#specifier` using the `imports` of `package.json`.
pub fn apply_imports(imports: &Value, specifier: &str) -> Vec<String> {
    let mut resolved = Vec::new();
    if let (true, Value::Object(imports)) = (specifier.starts_with('#'), imports) {
        for (pattern, target) in imports {
            let matches = match pattern.split_once('*') {
                Some((prefix, suffix)) => {
                    specifier.len() >= prefix.len() + suffix.len()
                        && specifier.starts_with(prefix)
                        && specifier.ends_with(suffix)
                }
                None => pattern == specifier,
            };
            if matches {
                collect_strings(target, &mut resolved);
            }
        }
    }
    if resolved.is_empty() {
        resolved.push(specifier.to_string());
    }
    resolved
}

/// Conditions can be nested. Any of them may apply.
fn collect_strings(value: &Value, strings: &mut Vec<String>) {
    match value {
        Value::String(string) if !string.is_empty() => strings.push(string.clone()),
        Value::Object(map) => map
            .values()
            .for_each(|value| collect_strings(value, strings)),
        Value::Array(items) => items
            .iter()
            .for_each(|value| collect_strings(value, strings)),
        _ => {}
    }
}

/// Finds the file that `require` would load.
pub fn resolve_module(path: &Path) -> Option<PathBuf> {
    let with_extension = |path: &Path| {
        ["", ".js", ".json", ".cjs", ".mjs", ".ts"]
            .iter()
            .map(|extension| {
                let mut file = path.as_os_str().to_owned();
                file.push(extension);
                PathBuf::from(file)
            })
            .find(|file| file.is_file())
    };
    with_extension(path).or_else(|| {
        let manifest = read_json(&path.join("package.json")).ok();
        manifest
            .and_then(|manifest| with_extension(&path.join(manifest.get("main")?.as_str()?)))
            .or_else(|| with_extension(&path.join("index")))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_names() {
        let cases = [
            ("a", Some("a")),
            ("a/b/c", Some("a")),
            ("@a/b", Some("@a/b")),
            ("@a/b/c", Some("@a/b")),
            ("./a", Some(".")),
            ("../a", Some("..")),
            ("/a", None),
            ("", None),
            ("@a", None),
        ];
        for (specifier, expected) in cases {
            assert_eq!(package_name(specifier).as_deref(), expected, "{specifier}");
        }
    }

    #[test]
    fn types_packages() {
        assert_eq!(types_package("fs"), "@types/node");
        assert_eq!(types_package("react"), "@types/react");
        assert_eq!(types_package("@a/b"), "@types/a__b");
    }
}
