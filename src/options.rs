//! Command line arguments and configuration files.

use std::{
    env, fs,
    path::{Path, PathBuf},
};

use serde_json::{Map, Value};

use crate::{
    project,
    value::{parse_json, parse_yaml, strings},
};

/// The options that only depcheck has.
const DEPCHECK: &[&str] = &[
    "detectors",
    "ignore-bin-package",
    "ignore-dirs",
    "ignore-path",
    "ignore-patterns",
    "ignores",
    "json",
    "oneline",
    "parsers",
    "quiet",
    "skip-missing",
    "specials",
];

/// Whether to give depcheck's report: if there is one of its options, or if
/// there are no options and the project has a configuration for depcheck.
pub fn is_for_depcheck(args: &[String]) -> Result<bool, String> {
    let mut depcheck = None;
    let mut other = None;
    let mut dir = None;
    let mut args = args.iter().peekable();
    while let Some(arg) = args.next() {
        let (name, value) = match arg.split_once('=') {
            Some((name, value)) => (name, Some(value.to_string())),
            None => (arg.as_str(), None),
        };
        let mut value = || value.clone().or_else(|| args.next().cloned());
        match name {
            "--directory" => dir = value().or(dir),
            // Both have this one, so the file tells.
            "-c" | "--config" => {
                let file = value().unwrap_or_default();
                match read_config(Path::new(&file)).is_ok_and(|config| is_depcheck(&config)) {
                    true => depcheck = depcheck.or(Some(arg)),
                    false => other = other.or(Some(arg)),
                }
            }
            _ if !arg.starts_with('-') => dir = dir.or(Some(arg.clone())),
            _ if DEPCHECK
                .iter()
                .any(|option| name[1..] == format!("-{option}")) =>
            {
                depcheck = depcheck.or(Some(arg));
            }
            _ => other = other.or(Some(arg)),
        }
    }
    Ok(match (depcheck, other) {
        (Some(depcheck), Some(other)) if project::has_option(other) => {
            return Err(format!("{depcheck} can't be used with {other}"));
        }
        (Some(_), _) => true,
        (None, Some(_)) => false,
        (None, None) => {
            let dir = dir.unwrap_or_else(|| ".".to_string());
            let dir = Path::new(&dir);
            dir.join(".depcheckignore").exists() || find_config(dir)?.is_some()
        }
    })
}

/// Whether the content of a configuration file is for depcheck.
fn is_depcheck(config: &Value) -> bool {
    let mut keys = config.as_object().into_iter().flatten();
    keys.any(|(key, _)| DEPCHECK.contains(&kebab_case(key).as_str()))
}

#[derive(Debug, Default)]
pub struct Options {
    pub dir: String,
    pub ignore_bin_package: bool,
    pub skip_missing: bool,
    pub json: bool,
    pub oneline: bool,
    pub quiet: bool,
    pub ignores: Vec<String>,
    pub ignore_path: Option<String>,
    pub ignore_patterns: Vec<String>,
    /// Globs with the names of their parsers.
    pub parsers: Option<Vec<(String, Vec<String>)>>,
    pub detectors: Option<Vec<String>>,
    pub specials: Option<Vec<String>>,
}

impl Options {
    /// Arguments take precedence over the configuration file.
    pub fn read(args: &[String]) -> Result<Self, String> {
        let (dir, args) = parse_args(args)?;
        let file = match args.get("config").and_then(Value::as_str) {
            Some(path) => Some(read_config(Path::new(path))?),
            None => find_config(Path::new(&dir))?,
        };
        let mut values = Map::new();
        if let Some(Value::Object(file)) = file {
            values.extend(
                file.into_iter()
                    .map(|(key, value)| (kebab_case(&key), value)),
            );
        }
        values.extend(args);

        let flag = |name: &str| values.get(name).and_then(Value::as_bool).unwrap_or(false);
        let list = |name: &str| -> Option<Vec<String>> {
            let value = values.get(name)?;
            Some(strings(Some(value)).into_iter().map(String::from).collect())
        };
        let mut ignore_patterns = list("ignore-dirs").unwrap_or_default();
        ignore_patterns.extend(list("ignore-patterns").unwrap_or_default());

        Ok(Self {
            dir,
            ignore_bin_package: flag("ignore-bin-package"),
            skip_missing: flag("skip-missing"),
            json: flag("json"),
            oneline: flag("oneline"),
            quiet: flag("quiet"),
            ignores: list("ignores").unwrap_or_default(),
            ignore_path: values
                .get("ignore-path")
                .and_then(Value::as_str)
                .map(String::from),
            ignore_patterns,
            parsers: values.get("parsers").and_then(Value::as_object).map(|map| {
                map.iter()
                    .map(|(glob, names)| {
                        let names = strings(Some(names)).into_iter().map(String::from);
                        (glob.clone(), names.collect())
                    })
                    .collect()
            }),
            detectors: list("detectors"),
            specials: list("specials"),
        })
    }
}

/// Returns the directory and the other options.
fn parse_args(args: &[String]) -> Result<(String, Map<String, Value>), String> {
    let mut dir = None;
    let mut values = Map::new();
    let mut args = args.iter().peekable();
    while let Some(arg) = args.next() {
        let Some(option) = arg.strip_prefix("--") else {
            if arg.starts_with('-') {
                return Err(format!("Unknown option: {arg}"));
            }
            // Like depcheck, use the first directory.
            dir.get_or_insert_with(|| arg.clone());
            continue;
        };
        let (name, value) = match option.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (option, None),
        };
        match name {
            "ignore-bin-package" | "skip-missing" | "json" | "oneline" | "quiet" => {
                let value = value.or_else(|| {
                    let is_value = |next: &&String| matches!(next.as_str(), "true" | "false");
                    args.next_if(|next| is_value(next)).map(String::as_str)
                });
                values.insert(name.to_string(), Value::Bool(value != Some("false")));
            }
            "config" | "ignore-path" | "ignores" | "ignore-dirs" | "ignore-patterns"
            | "parsers" | "detectors" | "specials" => {
                let value = value
                    .or_else(|| args.next().map(String::as_str))
                    .ok_or_else(|| format!("--{name} needs a value"))?;
                values.insert(name.to_string(), parse_value(name, unquote(value)));
            }
            "directory" => {
                let value = value.map(String::from).or_else(|| args.next().cloned());
                dir = Some(value.ok_or("--directory needs a value")?);
            }
            // depcheck ignores options it doesn't know.
            _ => {}
        }
    }
    Ok((dir.unwrap_or_else(|| ".".to_string()), values))
}

fn parse_value(name: &str, value: &str) -> Value {
    let split = |value: &str, separator: char| -> Value {
        value.split(separator).map(String::from).collect()
    };
    match name {
        "config" | "ignore-path" => value.into(),
        "parsers" => value
            .split(',')
            .map(|pair| {
                let (glob, names) = pair.split_once(':').unwrap_or((pair, ""));
                (glob.to_string(), split(names, '&'))
            })
            .collect::<Map<_, _>>()
            .into(),
        _ => split(value, ','),
    }
}

/// Removes quotes around a value, which some shells leave in place.
fn unquote(value: &str) -> &str {
    ['"', '\'']
        .iter()
        .find_map(|quote| value.strip_prefix(*quote)?.strip_suffix(*quote))
        .unwrap_or(value)
}

fn kebab_case(key: &str) -> String {
    let mut name = String::new();
    for c in key.chars() {
        match c {
            '_' => name.push('-'),
            c if c.is_ascii_uppercase() => {
                name.push('-');
                name.push(c.to_ascii_lowercase());
            }
            c => name.push(c),
        }
    }
    name
}

/// Looks for a configuration file in the directory and those above it, up to
/// the home directory.
fn find_config(dir: &Path) -> Result<Option<Value>, String> {
    const FILES: &[&str] = &[
        ".depcheckrc",
        ".depcheckrc.json",
        ".depcheckrc.yaml",
        ".depcheckrc.yml",
    ];
    let Ok(dir) = std::path::absolute(dir) else {
        return Ok(None);
    };
    let home = env::var_os("HOME")
        .or_else(|| env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    for dir in dir.ancestors() {
        if let Ok(manifest) = crate::package::read_json(&dir.join("package.json")) {
            if let Some(config) = manifest.get("depcheck") {
                return Ok(Some(config.clone()));
            }
        }
        for file in FILES {
            let path = dir.join(file);
            let is_used = fs::read_to_string(&path).is_ok_and(|text| !text.trim().is_empty());
            if is_used {
                return read_config(&path).map(Some);
            }
        }
        if Some(dir) == home.as_deref() {
            break;
        }
    }
    Ok(None)
}

fn read_config(path: &Path) -> Result<Value, String> {
    let fail = |reason: &str| format!("Error parsing {}: {reason}", path.display());
    let source = fs::read_to_string(path).map_err(|error| fail(&error.to_string()))?;
    let config = if path
        .extension()
        .is_some_and(|extension| extension == "json")
    {
        parse_json(&source)
    } else {
        parse_yaml(&source)
    };
    config
        .filter(Value::is_object)
        .ok_or_else(|| fail("it isn't a valid configuration"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(args: &[&str]) -> Options {
        let args: Vec<String> = args.iter().map(ToString::to_string).collect();
        Options::read(&args).unwrap()
    }

    #[test]
    fn arguments() {
        let options = check(&["a", "--json", "--ignores", "b,c", "--skip-missing=false"]);
        assert_eq!(options.dir, "a");
        assert!(options.json && !options.skip_missing);
        assert_eq!(options.ignores, ["b", "c"]);

        let options = check(&["--parsers=\"*.a:jsx&es6,*.b:vue\""]);
        let parsers = options.parsers.unwrap();
        assert_eq!(parsers[0].0, "*.a");
        assert_eq!(parsers[0].1, ["jsx", "es6"]);
        assert_eq!(parsers[1].1, ["vue"]);
    }

    #[test]
    fn tells_reports_apart() {
        let is_for_depcheck = |args: &[&str]| {
            let args: Vec<String> = args.iter().map(ToString::to_string).collect();
            is_for_depcheck(&args)
        };
        for (args, expected) in [
            (&["/a", "--json"][..], Ok(true)),
            (&["/a", "--ignores", "b", "--unknown"], Ok(true)),
            (&["/a"], Ok(false)),
            (&["/a", "--include", "files"], Ok(false)),
            (
                &["--json", "--production"],
                Err("--json can't be used with --production".to_string()),
            ),
        ] {
            assert_eq!(is_for_depcheck(args), expected, "{args:?}");
        }
    }

    #[test]
    fn config_keys() {
        assert_eq!(kebab_case("ignoreBinPackage"), "ignore-bin-package");
        assert_eq!(kebab_case("skip-missing"), "skip-missing");
    }
}
