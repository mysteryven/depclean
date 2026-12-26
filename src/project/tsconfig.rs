//! The parts of `tsconfig.json` that say where files come from.

use std::{collections::HashSet, fs, path::Path};

use serde_json::{Map, Value};

use super::path::{dirname, join};
use crate::value;

/// Output in `out_dir` is made from `src_dir`.
#[derive(Clone, Debug, PartialEq)]
pub struct SourceMap {
    pub src_dir: String,
    pub out_dir: String,
}

#[derive(Default)]
pub struct TsConfig {
    /// The longest output directory comes first.
    pub source_maps: Vec<SourceMap>,
    /// Aliases, with absolute targets.
    pub paths: Vec<(String, Vec<String>)>,
    /// Directories that count as one.
    pub root_dirs: Vec<String>,
    pub files: Vec<String>,
    pub include: Vec<String>,
    pub exclude: Vec<String>,
}

pub fn read(dir: &str) -> Option<TsConfig> {
    let path = join(dir, "tsconfig.json");
    let options = Options::read(&path, &mut HashSet::new())?;
    let mut maps = Vec::new();
    let mut paths = options.paths;
    if let Some(base_url) = options.base_url {
        paths.push(("*".to_string(), vec![join(&base_url, "*")]));
    }
    let (mut out_dir, mut root_dir) = (options.out_dir.clone(), options.root_dir.clone());

    let mut seen = HashSet::from([path]);
    let mut references = options.references;
    while !references.is_empty() {
        for reference in std::mem::take(&mut references) {
            let file = match Path::new(&reference).is_file() {
                true => reference,
                false => join(&reference, "tsconfig.json"),
            };
            if !seen.insert(file.clone()) {
                continue;
            }
            let Some(referenced) = Options::read(&file, &mut HashSet::new()) else {
                continue;
            };
            paths.extend(referenced.paths);
            match (&referenced.root_dir, &referenced.out_dir) {
                (Some(src_dir), Some(out_dir)) if src_dir != out_dir => maps.push(SourceMap {
                    src_dir: src_dir.clone(),
                    out_dir: out_dir.clone(),
                }),
                (Some(_), Some(_)) => {}
                _ => references.extend(referenced.references),
            }
            out_dir = out_dir.or(referenced.out_dir);
            root_dir = root_dir.or(referenced.root_dir);
        }
    }

    let src = join(dir, "src");
    let has_src = Path::new(&src).is_dir();
    let has_root = root_dir.is_some();
    let src_dir = root_dir.unwrap_or(if has_src { src } else { dir.to_string() });
    let mut add = |src_dir: String, out_dir: String| {
        let map = SourceMap { src_dir, out_dir };
        if !maps.contains(&map) {
            maps.push(map);
        }
    };
    match out_dir {
        Some(out_dir) => {
            let is_guess = !has_root && src_dir != dir;
            add(src_dir, out_dir.clone());
            if is_guess {
                add(dir.to_string(), out_dir);
            }
        }
        None => add(src_dir.clone(), src_dir),
    }
    maps.sort_by_key(|map| std::cmp::Reverse(map.out_dir.len()));

    let mut exclude = options.exclude.unwrap_or_default();
    exclude.push("node_modules/**".to_string());
    if let Some(out_dir) = options.out_dir {
        exclude.push(join(&out_dir, "**"));
    }
    // Without either, everything is included.
    let include = match (&options.files, options.include) {
        (_, Some(include)) => include,
        (Some(_), None) => Vec::new(),
        (None, None) => vec![join(dir, "**/*")],
    };
    Some(TsConfig {
        source_maps: maps,
        paths,
        root_dirs: options.root_dirs.unwrap_or_default(),
        files: options.files.unwrap_or_default(),
        include,
        exclude,
    })
}

#[derive(Default)]
struct Options {
    out_dir: Option<String>,
    root_dir: Option<String>,
    base_url: Option<String>,
    paths: Vec<(String, Vec<String>)>,
    root_dirs: Option<Vec<String>>,
    references: Vec<String>,
    files: Option<Vec<String>>,
    /// Absolute patterns.
    include: Option<Vec<String>>,
    exclude: Option<Vec<String>>,
}

impl Options {
    /// Reads the file with what it extends.
    fn read(path: &str, seen: &mut HashSet<String>) -> Option<Self> {
        if !seen.insert(path.to_string()) {
            return None;
        }
        let config = value::parse_json(&fs::read_to_string(path).ok()?)?;
        let dir = dirname(path);
        let mut options = Self::default();
        for base in strings(config.get("extends")).unwrap_or_default() {
            let base = find_base(dir, &base).and_then(|base| Self::read(&base, seen));
            if let Some(base) = base {
                options.out_dir = base.out_dir.or(options.out_dir);
                options.root_dir = base.root_dir.or(options.root_dir);
                options.base_url = base.base_url.or(options.base_url);
                options.root_dirs = base.root_dirs.or(options.root_dirs);
                options.files = base.files.or(options.files);
                options.include = base.include.or(options.include);
                options.exclude = base.exclude.or(options.exclude);
                if !base.paths.is_empty() {
                    options.paths = base.paths;
                }
            }
        }

        let none = Map::new();
        let compiler = config.get("compilerOptions").and_then(Value::as_object);
        let compiler = compiler.unwrap_or(&none);
        let directory = |key: &str| {
            let value = compiler.get(key)?.as_str()?;
            Some(join(dir, &value.replace("${configDir}", ".")))
        };
        options.out_dir = directory("outDir").or(options.out_dir);
        options.root_dir = directory("rootDir").or(options.root_dir);
        options.base_url = directory("baseUrl").or(options.base_url);
        if let Some(Value::Object(paths)) = compiler.get("paths") {
            let base = options.base_url.clone().unwrap_or_else(|| dir.to_string());
            options.paths = resolve_paths(paths, &base);
        }
        if let Some(dirs) = strings(compiler.get("rootDirs")) {
            let dirs = dirs.into_iter();
            let dirs = dirs.map(|path| join(dir, &path.replace("${configDir}", ".")));
            options.root_dirs = Some(dirs.collect());
        }
        let to_absolute = |key: &str| -> Option<Vec<String>> {
            let paths = strings(config.get(key))?.into_iter();
            Some(paths.map(|path| join(dir, &path)).collect())
        };
        options.files = to_absolute("files").or(options.files);
        // A directory stands for all files in it.
        let to_patterns = |paths: Vec<String>| -> Vec<String> {
            let paths = paths.into_iter().map(|path| {
                let name = path.rsplit('/').next().unwrap_or_default();
                match path.contains(['*', '?']) || name.contains('.') {
                    true => path,
                    false => join(&path, "**/*"),
                }
            });
            paths.collect()
        };
        options.include = to_absolute("include").map(to_patterns).or(options.include);
        options.exclude = to_absolute("exclude").map(to_patterns).or(options.exclude);
        let references = config.get("references").and_then(Value::as_array);
        let references = references.into_iter().flatten();
        options.references = references
            .filter_map(|reference| Some(join(dir, reference.get("path")?.as_str()?)))
            .collect();
        Some(options)
    }
}

/// Makes the targets of aliases absolute.
pub fn resolve_paths(paths: &Map<String, Value>, base: &str) -> Vec<(String, Vec<String>)> {
    let paths = paths.iter().map(|(alias, targets)| {
        let targets = strings(Some(targets)).unwrap_or_default().into_iter();
        (
            alias.clone(),
            targets.map(|target| join(base, &target)).collect(),
        )
    });
    paths.collect()
}

/// The targets of the aliases that match, and what their `*` stands for.
pub fn targets_of<'a>(
    paths: &'a [(String, Vec<String>)],
    specifier: &'a str,
) -> impl Iterator<Item = (&'a str, &'a str)> {
    paths.iter().flat_map(move |(alias, targets)| {
        let rest = match alias.split_once('*') {
            Some((prefix, _)) => specifier.strip_prefix(prefix),
            None => (alias == specifier).then_some(""),
        };
        let targets = targets.iter();
        targets.filter_map(move |target| Some((target.as_str(), rest?)))
    })
}

fn strings(value: Option<&Value>) -> Option<Vec<String>> {
    value?;
    Some(
        value::strings(value)
            .into_iter()
            .map(String::from)
            .collect(),
    )
}

fn find_base(dir: &str, base: &str) -> Option<String> {
    let find = |path: String| {
        let files = ["", ".json", "/tsconfig.json"].map(|end| format!("{path}{end}"));
        files.into_iter().find(|file| Path::new(file).is_file())
    };
    if base.starts_with(['.', '/']) {
        return find(join(dir, base));
    }
    let mut dirs = Path::new(dir).ancestors();
    dirs.find_map(|dir| {
        find(join(
            &super::path::to_text(dir),
            &format!("node_modules/{base}"),
        ))
    })
}
