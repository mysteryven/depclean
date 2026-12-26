//! Paths as text with `/`, which patterns can be matched with.

use std::path::Path;

pub fn to_text(path: &Path) -> String {
    let path = path.to_string_lossy();
    if cfg!(windows) {
        let path = path.replace('\\', "/");
        // What `canonicalize` puts before them.
        path.strip_prefix("//?/").map_or(path.clone(), String::from)
    } else {
        path.into_owned()
    }
}

/// Whether it starts at the top, as in `/a`, or `C:/a` on Windows.
pub fn is_absolute(path: &str) -> bool {
    let mut chars = path.chars();
    match chars.next() {
        Some('/') => true,
        Some(drive) => drive.is_ascii_alphabetic() && chars.as_str().starts_with(":/"),
        None => false,
    }
}

/// Whether a specifier is a path, and not a name.
pub fn is_path(specifier: &str) -> bool {
    specifier.starts_with('.') || is_absolute(specifier)
}

/// Joins and removes `.` and `..`. An absolute `path` replaces `dir`.
pub fn join(dir: &str, path: &str) -> String {
    let dir = if is_absolute(path) { "" } else { dir };
    let mut parts: Vec<&str> = Vec::new();
    for part in dir.split('/').chain(path.split('/')) {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|last| *last != "..") => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    let joined = parts.join("/");
    if path.starts_with('/') || dir.starts_with('/') {
        format!("/{joined}")
    } else {
        joined
    }
}

/// `path` relative to `dir`, if it is in it.
pub fn relative<'a>(dir: &str, path: &'a str) -> Option<&'a str> {
    if path == dir {
        return Some("");
    }
    path.strip_prefix(dir)?.strip_prefix('/')
}

/// The path from `dir` to another one, as in `./a` and `../a`. Both are absolute.
pub fn path_between(dir: &str, path: &str) -> String {
    let split = |path: &str| -> Vec<String> {
        let parts = path.split('/').filter(|part| !part.is_empty());
        parts.map(String::from).collect()
    };
    let (from, to) = (split(dir), split(path));
    let shared = from.iter().zip(&to).take_while(|(from, to)| from == to);
    let shared = shared.count();
    let mut parts = vec!["..".to_string(); from.len() - shared];
    if parts.is_empty() {
        parts.push(".".to_string());
    }
    parts.extend_from_slice(&to[shared..]);
    parts.join("/")
}

pub fn dirname(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// The extension with its dot, or nothing.
pub fn extension(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rfind('.')
        .filter(|start| *start > 0)
        .map_or("", |start| &name[start..])
}

pub fn is_in_node_modules(path: &str) -> bool {
    path.split('/').any(|part| part == "node_modules")
}

pub fn is_declaration(path: &str) -> bool {
    [".d.ts", ".d.mts", ".d.cts"]
        .iter()
        .any(|extension| path.ends_with(extension))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn between() {
        let cases = [
            ("/a", "/a", "."),
            ("/a", "/a/b", "./b"),
            ("/a/b", "/a/c", "../c"),
            ("/a/b/c", "/a", "../.."),
        ];
        for (dir, path, expected) in cases {
            assert_eq!(path_between(dir, path), expected);
        }
    }

    #[test]
    fn joins() {
        assert_eq!(join("/a/b", "../c/./d"), "/a/c/d");
        assert_eq!(join("a", "**/*.js"), "a/**/*.js");
        assert_eq!(join("", "../a"), "../a");
        assert_eq!(join("/a", "/b/"), "/b");
        assert_eq!(join("C:/a", "../b"), "C:/b");
        assert_eq!(join("C:/a", "D:/b"), "D:/b");
    }

    #[test]
    fn knows_paths() {
        for path in ["./a", "../a", "/a", "C:/a"] {
            assert!(is_path(path), "{path}");
        }
        for name in ["a", "a/b", "@a/b", "a:b", "ab:/c", ""] {
            assert!(!is_path(name), "{name}");
        }
    }
}
