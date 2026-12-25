//! Command line arguments and configuration files.

use std::{
    env, fs,
    path::{Path, PathBuf},
};

use serde_json::{Map, Value};

use crate::value::{parse_json, parse_yaml, strings};

pub const HELP: &str = "\
Usage: depclean [DIRECTORY]

Options:
  --config=FILE            A config file to be parsed
  --ignore-bin-package     Ignore packages with a bin entry
  --skip-missing           Skip calculation of missing dependencies
  --json                   Output results as JSON
  --oneline                Output results as space separated string
  --ignores=LIST           Comma separated package list to ignore
  --ignore-dirs=LIST       Comma separated folder names to ignore (deprecated)
  --ignore-path=FILE       Path to a file with patterns describing files to ignore
  --ignore-patterns=LIST   Comma separated patterns describing files to ignore
  --parsers=LIST           Comma separated glob:parser pair list
  --detectors=LIST         Comma separated detector list
  --specials=LIST          Comma separated special parser list
  --quiet                  Suppress the \"No depcheck issue\" message
  -h, --help               Show this help
  -V, --version            Show version number";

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

pub enum Command {
    Check(Options),
    Help,
    Version,
}

impl Options {
    /// Arguments take precedence over the configuration file.
    pub fn read(args: &[String]) -> Result<Command, String> {
        let (dir, args) = match parse_args(args)? {
            Args::Help => return Ok(Command::Help),
            Args::Version => return Ok(Command::Version),
            Args::Check(dir, args) => (dir, args),
        };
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

        Ok(Command::Check(Self {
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
        }))
    }
}

enum Args {
    Help,
    Version,
    Check(String, Map<String, Value>),
}

fn parse_args(args: &[String]) -> Result<Args, String> {
    let mut dir = None;
    let mut values = Map::new();
    let mut args = args.iter().peekable();
    while let Some(arg) = args.next() {
        let Some(option) = arg.strip_prefix("--") else {
            match arg.as_str() {
                "-h" => return Ok(Args::Help),
                "-V" => return Ok(Args::Version),
                _ if arg.starts_with('-') => return Err(format!("Unknown option: {arg}")),
                // Like depcheck, use the first directory.
                _ => {
                    dir.get_or_insert_with(|| arg.clone());
                    continue;
                }
            }
        };
        let (name, value) = match option.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (option, None),
        };
        match name {
            "help" => return Ok(Args::Help),
            "version" => return Ok(Args::Version),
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
            // depcheck ignores options it doesn't know.
            _ => {}
        }
    }
    Ok(Args::Check(dir.unwrap_or_else(|| ".".to_string()), values))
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
        match Options::read(&args) {
            Ok(Command::Check(options)) => options,
            _ => panic!("expected options"),
        }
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
    fn config_keys() {
        assert_eq!(kebab_case("ignoreBinPackage"), "ignore-bin-package");
        assert_eq!(kebab_case("skip-missing"), "skip-missing");
    }
}
