//! Paths as text with `/`, which patterns can be matched with.

use std::path::Path;

pub fn to_text(path: &Path) -> String {
    let path = path.to_string_lossy();
    if cfg!(windows) {
        path.replace('\\', "/")
    } else {
        path.into_owned()
    }
}

/// Joins and removes `.` and `..`. An absolute `path` replaces `dir`.
pub fn join(dir: &str, path: &str) -> String {
    let is_absolute = Path::new(path).is_absolute();
    let mut parts: Vec<&str> = Vec::new();
    let dir = if is_absolute { "" } else { dir };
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
    if (is_absolute || dir.starts_with('/')) && !cfg!(windows) {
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
    fn joins() {
        assert_eq!(join("/a/b", "../c/./d"), "/a/c/d");
        assert_eq!(join("a", "**/*.js"), "a/**/*.js");
        assert_eq!(join("", "../a"), "../a");
        assert_eq!(join("/a", "/b/"), "/b");
    }
}
