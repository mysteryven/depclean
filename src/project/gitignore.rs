//! Whether Git ignores a file, also one that doesn't exist.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
};

use ignore::{
    gitignore::{Gitignore, GitignoreBuilder},
    Match,
};

/// Reads the rules of each directory once.
#[derive(Default)]
pub struct GitIgnore {
    dirs: RwLock<HashMap<PathBuf, Arc<Rules>>>,
}

struct Rules {
    /// The ones that count most come first.
    files: Vec<Gitignore>,
    is_root: bool,
}

impl GitIgnore {
    pub fn is_ignored(&self, path: &str) -> bool {
        if path
            .split('/')
            .any(|part| part == ".git" || part == "node_modules")
        {
            return true;
        }
        let path = Path::new(path);
        // No rule brings back what is in an ignored directory.
        let above = path.ancestors().skip(1);
        self.is_named(path, false)
            || above
                .take_while(|dir| !self.rules(dir).is_root)
                .any(|dir| self.is_named(dir, true))
    }

    /// Whether a rule names this file or directory, and not one that it is in.
    pub fn is_named(&self, path: &Path, is_dir: bool) -> bool {
        self.has_rule(path, |rules, path| rules.matched(path, is_dir))
    }

    fn has_rule(
        &self,
        path: &Path,
        find: impl for<'r> Fn(&'r Gitignore, &Path) -> Match<&'r ignore::gitignore::Glob>,
    ) -> bool {
        for dir in path.ancestors().skip(1) {
            let rules = self.rules(dir);
            for file in &rules.files {
                let found = find(file, path);
                if !found.is_none() {
                    return found.is_ignore();
                }
            }
            if rules.is_root {
                break;
            }
        }
        false
    }

    fn rules(&self, dir: &Path) -> Arc<Rules> {
        if let Some(rules) = self.dirs.read().unwrap().get(dir) {
            return rules.clone();
        }
        let rules = Arc::new(Rules::read(dir));
        let mut dirs = self.dirs.write().unwrap();
        dirs.insert(dir.to_path_buf(), rules.clone());
        rules
    }
}

impl Rules {
    fn read(dir: &Path) -> Self {
        let is_root = dir.join(".git").exists();
        let names = [".gitignore", ".git/info/exclude"];
        let names = names.iter().take(1 + usize::from(is_root));
        let files = names.map(|name| dir.join(name));
        let files = files.filter(|file| file.is_file()).map(|file| {
            // The patterns in `info/exclude` are relative to the repository.
            let mut builder = GitignoreBuilder::new(dir);
            builder.add(file);
            builder.build().unwrap_or_else(|_| Gitignore::empty())
        });
        Self {
            files: files.collect(),
            is_root,
        }
    }
}
