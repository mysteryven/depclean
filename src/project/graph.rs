//! Which files use which exports of a file, directly or through re-exports.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use super::imports::{Module, Use, LOADER, OPAQUE, STAR};

/// The index of a file.
pub type File = usize;

type Files = BTreeSet<File>;

/// How other files use a file.
#[derive(Default)]
pub struct Links {
    /// Members with the local name in front, such as `a.b`.
    pub members: HashSet<String>,
    /// Local names with a member in `members`.
    owners: HashSet<String>,
    pub enumerated: HashSet<String>,
    imported: BTreeMap<String, Files>,
    /// By the name of the export, then its local name.
    renamed: BTreeMap<String, BTreeMap<String, Files>>,
    namespaces: BTreeMap<String, Files>,
    re_exported: BTreeMap<String, Files>,
    re_exported_as: BTreeMap<String, BTreeMap<String, Files>>,
    re_exported_namespaces: BTreeMap<String, Files>,
}

impl Links {
    fn add(&mut self, used: Use, by: File) {
        let links = match used {
            Use::Named { name, alias: None } => self.imported.entry(name),
            Use::Named {
                name,
                alias: Some(alias),
            } => self.renamed.entry(name).or_default().entry(alias),
            Use::Namespace(name) => self.namespaces.entry(name),
            Use::ReExport { name, alias: None } => self.re_exported.entry(name),
            Use::ReExport {
                name,
                alias: Some(alias),
            } => self.re_exported_as.entry(name).or_default().entry(alias),
            Use::ReExportNamespace(name) => self.re_exported_namespaces.entry(name),
            Use::Member(path) => {
                if let Some((owner, _)) = path.split_once('.') {
                    self.owners.insert(owner.to_string());
                }
                self.members.insert(path);
                return;
            }
            Use::Enumerated(name) => {
                self.enumerated.insert(name);
                return;
            }
        };
        links.or_default().insert(by);
    }

    /// Whether the namespace is passed on as a whole and nothing else is known.
    fn has_only_namespaces(&self) -> bool {
        let mut names = self.namespaces.keys();
        !self.namespaces.is_empty()
            && names.all(|name| self.members.contains(name) && !self.owners.contains(name))
    }
}

pub struct Node {
    pub module: Module,
    pub is_entry: bool,
    /// The files that this declaration file is for.
    pub declares: Vec<File>,
    /// Something outside of the code uses everything it exports.
    pub is_opaque: bool,
    pub links: Option<Links>,
}

pub struct Graph {
    pub nodes: Vec<Node>,
}

/// The result of looking for uses of an export.
#[derive(Default)]
pub struct Reference {
    pub is_used: bool,
    /// The entry that exports it, and as what.
    pub entry: Option<File>,
    pub exported_as: BTreeSet<String>,
}

struct Search {
    traverses_entries: bool,
    /// Whether `export *` in an entry uses all members.
    accepts_star: bool,
    seen: HashSet<(File, String)>,
    found: Reference,
}

impl Search {
    fn is_complete(&self) -> bool {
        self.found.is_used && (self.traverses_entries || self.found.entry.is_some())
    }

    fn succeed(&mut self) -> bool {
        self.found.is_used = true;
        self.is_complete()
    }
}

fn join(name: &str, rest: &str) -> String {
    match rest {
        "" => name.to_string(),
        rest => format!("{name}.{rest}"),
    }
}

impl Graph {
    pub fn add(&mut self, target: File, used: Use, by: File) {
        let links = self.nodes[target].links.get_or_insert_default();
        links.add(used, by);
    }

    pub fn add_import(&mut self, target: File) {
        self.nodes[target].links.get_or_insert_default();
    }

    pub fn find(
        &self,
        file: File,
        id: &str,
        traverses_entries: bool,
        accepts_star: bool,
    ) -> Reference {
        let mut search = Search {
            traverses_entries,
            accepts_star,
            seen: HashSet::new(),
            found: Reference::default(),
        };
        self.search(&mut search, file, id, false);
        search.found
    }

    /// Returns whether the search is over.
    fn search(&self, search: &mut Search, file: File, id: &str, is_star: bool) -> bool {
        let node = &self.nodes[file];
        if node.is_entry && search.found.entry.is_none() {
            search.found.entry = Some(file);
        }
        if search.found.entry == Some(file) {
            search.found.exported_as.insert(id.to_string());
        }
        if search.is_complete() {
            return true;
        }
        let (name, rest) = id.split_once('.').unwrap_or((id, ""));
        if !search.seen.insert((file, name.to_string())) {
            return false;
        }
        if search.accepts_star && node.is_entry && is_star && !rest.is_empty() {
            return search.succeed();
        }
        if node.is_entry && node.is_opaque {
            return search.succeed();
        }
        let Some(links) = &node.links else {
            return false;
        };

        if !search.found.is_used {
            let has_default = || {
                node.module
                    .exports
                    .iter()
                    .any(|export| export.name == "default")
            };
            let is_lazy = links.imported.contains_key(LOADER);
            let is_opaque = links.imported.contains_key(OPAQUE) || is_lazy && !has_default();
            let is_imported = links.imported.contains_key(name) || links.renamed.contains_key(name);
            let mut aliases = links.renamed.get(name).into_iter().flat_map(BTreeMap::keys);
            let is_used = is_opaque && !links.has_only_namespaces()
                || is_lazy && name == "default"
                || links.enumerated.contains(name)
                || is_imported && (rest.is_empty() || links.members.contains(id))
                || aliases.any(|alias| links.members.contains(&join(alias, rest)));
            if is_used && search.succeed() {
                return true;
            }
        }

        for namespace in links.namespaces.keys() {
            let path = join(namespace, id);
            if !search.found.is_used && links.members.contains(&path) && search.succeed() {
                return true;
            }
            for (alias, files) in links.re_exported_as.get(namespace).into_iter().flatten() {
                if self.follow(search, files, &join(alias, id), is_star) {
                    return true;
                }
            }
            if let Some(files) = links.re_exported_namespaces.get(namespace) {
                if self.follow(search, files, &path, is_star) {
                    return true;
                }
            }
        }
        if node.is_entry && !search.traverses_entries {
            return false;
        }
        for (alias, files) in links.re_exported_as.get(name).into_iter().flatten() {
            if self.follow(search, files, &join(alias, rest), is_star) {
                return true;
            }
        }
        let named = links.re_exported.get(name).map(|files| (files, is_star));
        let star = links.re_exported.get(STAR).map(|files| (files, true));
        if let Some((files, is_star)) = named.or(star) {
            if self.follow(search, files, id, is_star) {
                return true;
            }
        }
        links
            .re_exported_namespaces
            .iter()
            .any(|(namespace, files)| self.follow(search, files, &join(namespace, id), true))
    }

    fn follow(&self, search: &mut Search, files: &Files, id: &str, is_star: bool) -> bool {
        files
            .iter()
            .any(|file| self.search(search, *file, id, is_star))
    }

    /// Whether all members of an export are read, such as by `Object.keys`.
    pub fn is_enumerated(&self, file: File, id: &str) -> bool {
        self.enumerates(file, id, &mut HashSet::new())
    }

    fn enumerates(&self, file: File, id: &str, seen: &mut HashSet<(File, String)>) -> bool {
        if !seen.insert((file, id.to_string())) {
            return false;
        }
        let Some(links) = &self.nodes[file].links else {
            return false;
        };
        if links.enumerated.contains(id) {
            return true;
        }
        let same = links.re_exported.get(id).or(links.re_exported.get(STAR));
        let renamed = links.re_exported_as.get(id).into_iter().flatten();
        let mut next = same
            .map(|files| (id, files))
            .into_iter()
            .chain(renamed.map(|(alias, files)| (alias.as_str(), files)));
        next.any(|(id, files)| files.iter().any(|file| self.enumerates(*file, id, seen)))
    }

    /// Whether an export is only used as part of a namespace that is passed on,
    /// and the name of a namespace that has it.
    pub fn is_only_in_namespace(&self, file: File, id: &str) -> (bool, Option<String>) {
        self.only_in_namespace(file, id, &mut HashSet::new())
    }

    fn only_in_namespace(
        &self,
        file: File,
        id: &str,
        seen: &mut HashSet<File>,
    ) -> (bool, Option<String>) {
        let Some(links) = &self.nodes[file].links else {
            return (false, None);
        };
        if !seen.insert(file) {
            return (false, None);
        }
        let mut found = None;
        let mut next: Vec<(String, &Files)> = Vec::new();
        for namespace in links.namespaces.keys() {
            if !links.members.contains(namespace) || links.owners.contains(namespace) {
                return (false, Some(namespace.clone()));
            }
            found = Some(namespace.clone());
            let aliases = links.re_exported_as.get(namespace).into_iter().flatten();
            next.extend(aliases.map(|(alias, files)| (alias.clone(), files)));
        }
        let (name, rest) = id.split_once('.').unwrap_or((id, ""));
        let same = [
            links.re_exported.get(id),
            links.re_exported.get(STAR),
            links.imported.get(id),
        ];
        let renamed = links.re_exported_as.get(name).into_iter().flatten();
        next.extend(
            same.into_iter()
                .flatten()
                .map(|files| (id.to_string(), files)),
        );
        next.extend(renamed.map(|(alias, files)| (join(alias, rest), files)));
        let namespaces = links.re_exported_namespaces.iter();
        next.extend(namespaces.map(|(namespace, files)| (join(namespace, id), files)));
        let imported = links.renamed.get(id).into_iter().flatten();
        next.extend(imported.map(|(alias, files)| (alias.clone(), files)));
        for (id, files) in next {
            for file in files {
                match self.only_in_namespace(*file, &id, seen) {
                    (false, Some(namespace)) => return (false, Some(namespace)),
                    (_, Some(namespace)) => {
                        found.get_or_insert(namespace);
                    }
                    _ => {}
                }
            }
        }
        (found.is_some(), found)
    }
}
