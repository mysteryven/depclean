//! The commands that remove unused dependencies, and which ones are the most urgent.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

use serde_json::Value;

use super::{
    config::Workspace,
    issues::Issue,
    path::{dirname, join},
};
use crate::package::read_json;

/// With more than these, nobody reads them.
const MAX_COMMANDS: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Manager {
    Npm,
    Pnpm,
    Yarn,
    Bun,
}

const LOCKFILES: &[(&str, Manager)] = &[
    ("pnpm-lock.yaml", Manager::Pnpm),
    ("yarn.lock", Manager::Yarn),
    ("bun.lock", Manager::Bun),
    ("bun.lockb", Manager::Bun),
    ("package-lock.json", Manager::Npm),
    ("npm-shrinkwrap.json", Manager::Npm),
];

impl Manager {
    /// The one that the project or a directory around it uses.
    fn find(root: &str, manifest: &Value) -> Self {
        let field = manifest.get("packageManager").and_then(Value::as_str);
        match field.and_then(|field| field.split('@').next()) {
            Some("npm") => return Self::Npm,
            Some("pnpm") => return Self::Pnpm,
            Some("yarn") => return Self::Yarn,
            Some("bun") => return Self::Bun,
            _ => {}
        }
        for dir in Path::new(root).ancestors() {
            let mut lockfiles = LOCKFILES.iter();
            if let Some((_, manager)) = lockfiles.find(|(file, _)| dir.join(file).is_file()) {
                return *manager;
            }
            if dir.join(".git").exists() {
                break;
            }
        }
        Self::Npm
    }

    /// `workspace` has a directory and a name, unless it's the root.
    /// `needs_flag` is about the root of a project with workspaces in Yarn 1.
    fn command(self, workspace: Option<(&str, &str)>, names: &str, needs_flag: bool) -> String {
        match (self, workspace) {
            (Self::Npm, None) => format!("npm uninstall {names}"),
            (Self::Npm, Some((dir, _))) => format!("npm uninstall {names} -w {}", quote(dir)),
            (Self::Pnpm, None) => format!("pnpm remove {names}"),
            (Self::Pnpm, Some((dir, _))) => {
                format!(
                    "pnpm --filter {} remove {names}",
                    quote(&format!("./{dir}"))
                )
            }
            (Self::Yarn, None) if needs_flag => format!("yarn remove -W {names}"),
            (Self::Yarn, None) => format!("yarn remove {names}"),
            (Self::Yarn, Some((_, name))) => format!("yarn workspace {name} remove {names}"),
            (Self::Bun, None) => format!("bun remove {names}"),
            (Self::Bun, Some((dir, _))) => format!("bun remove --cwd {} {names}", quote(dir)),
        }
    }
}

/// A command for each `package.json`, or none if there would be too many.
/// `given` is the directory that depclean was started for.
pub fn find_commands(
    root: &str,
    given: &str,
    workspaces: &[Workspace],
    issues: &[Issue],
) -> Vec<String> {
    let mut unused: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for issue in issues {
        if is_unused(issue) {
            unused.entry(&issue.file).or_default().push(&issue.symbol);
        }
    }
    if unused.len() > MAX_COMMANDS {
        return Vec::new();
    }
    let top = workspaces.iter().find(|workspace| workspace.dir == root);
    let manager = Manager::find(root, top.map_or(&Value::Null, |top| &top.manifest));
    let needs_flag = workspaces.len() > 1 && !is_new_yarn(root);
    let start = match given {
        "." | "./" => String::new(),
        given => format!("cd {} && ", quote(given)),
    };
    let commands = unused.into_iter().map(|(file, names)| {
        let dir = dirname(file);
        let mut workspaces = workspaces.iter();
        let workspace = workspaces.find(|workspace| !dir.is_empty() && workspace.name == dir);
        let name = workspace.map(Workspace::package_name);
        let workspace = name.as_ref().map(|name| (dir, name.as_str()));
        let command = manager.command(workspace, &names.join(" "), needs_flag);
        format!("{start}{command}")
    });
    commands.collect()
}

/// The unused dependencies that run code when they are installed, if they are.
/// Most malicious packages do it like this, so there is no reason to keep one that
/// nothing needs. This only looks at the packages themselves, not at theirs.
pub fn find_scripts(root: &str, issues: &[Issue]) -> Vec<String> {
    let runs_code = |issue: &&Issue| {
        let dir = join(root, dirname(&issue.file));
        let mut dirs = Path::new(&dir).ancestors();
        let found = dirs.find_map(|dir| {
            let package = dir.join("node_modules").join(&issue.symbol);
            Some((read_json(&package.join("package.json")).ok()?, package))
        });
        found.is_some_and(|(manifest, package)| {
            let scripts = manifest.get("scripts");
            let has = |name| scripts.is_some_and(|scripts| scripts.get(name).is_some());
            // Without a script, npm compiles these.
            let is_native = || package.join("binding.gyp").is_file();
            ["preinstall", "install", "postinstall"]
                .into_iter()
                .any(has)
                || is_native()
        })
    };
    let unused = issues.iter().filter(|issue| is_unused(issue));
    let names = unused.filter(runs_code).map(|issue| issue.symbol.clone());
    names.collect::<BTreeSet<_>>().into_iter().collect()
}

fn is_unused(issue: &Issue) -> bool {
    matches!(issue.kind, "dependencies" | "devDependencies")
}

/// Yarn 2 and later have another configuration file and lockfile, and no `-W`.
fn is_new_yarn(root: &str) -> bool {
    let root = Path::new(root);
    let lockfile = fs::read_to_string(root.join("yarn.lock")).unwrap_or_default();
    root.join(".yarnrc.yml").is_file() || lockfile.contains("\n__metadata:")
}

fn quote(path: &str) -> String {
    let is_plain = |char: char| char.is_alphanumeric() || "/._-@:+~".contains(char);
    match path.chars().all(is_plain) {
        true => path.to_string(),
        false => format!("\"{path}\""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands() {
        let cases = [
            (
                Manager::Npm,
                "npm uninstall a b",
                "npm uninstall a b -w packages/c",
            ),
            (
                Manager::Pnpm,
                "pnpm remove a b",
                "pnpm --filter ./packages/c remove a b",
            ),
            (
                Manager::Yarn,
                "yarn remove a b",
                "yarn workspace @c/c remove a b",
            ),
            (
                Manager::Bun,
                "bun remove a b",
                "bun remove --cwd packages/c a b",
            ),
        ];
        for (manager, at_root, in_workspace) in cases {
            assert_eq!(manager.command(None, "a b", false), at_root);
            let workspace = Some(("packages/c", "@c/c"));
            assert_eq!(manager.command(workspace, "a b", true), in_workspace);
        }
        let command = Manager::Yarn.command(None, "a", true);
        assert_eq!(command, "yarn remove -W a");
    }

    #[test]
    fn quotes() {
        assert_eq!(quote("packages/a"), "packages/a");
        assert_eq!(quote("my packages/a"), "\"my packages/a\"");
    }
}
