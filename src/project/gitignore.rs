//! Whether Git ignores a file, also one that doesn't exist.

use std::path::Path;

use ignore::gitignore::{Gitignore, GitignoreBuilder};

pub fn is_ignored(path: &str) -> bool {
    if path
        .split('/')
        .any(|part| part == ".git" || part == "node_modules")
    {
        return true;
    }
    let path = Path::new(path);
    for dir in path.ancestors().skip(1) {
        let is_root = dir.join(".git").exists();
        let files = [".gitignore", ".git/info/exclude"];
        for name in files.iter().take(1 + usize::from(is_root)) {
            let file = dir.join(name);
            if !file.is_file() {
                continue;
            }
            // The patterns in `info/exclude` are relative to the repository.
            let mut builder = GitignoreBuilder::new(dir);
            builder.add(file);
            let rules = builder.build().unwrap_or_else(|_| Gitignore::empty());
            let found = rules.matched_path_or_any_parents(path, false);
            if !found.is_none() {
                return found.is_ignore();
            }
        }
        if is_root {
            break;
        }
    }
    false
}
