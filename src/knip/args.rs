//! Parses the arguments of a command the way Knip does, without knowing all of
//! its options.

use std::collections::{HashMap, HashSet};

/// What is known about the options of a command.
#[derive(Clone, Copy, Default)]
pub struct Options<'o> {
    /// These always have a value.
    pub strings: &'o [&'o str],
    /// These never have a value.
    pub booleans: &'o [&'o str],
    /// Only `strings` have a value.
    pub is_boolean_default: bool,
    /// An option, and other names for it.
    pub aliases: &'o [(&'o str, &'o [&'o str])],
    /// Keeps what comes after `--` out of the positionals.
    pub keeps_rest: bool,
    /// What comes after the first positional belongs to that.
    pub stops_early: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum Value {
    Flag(bool),
    Text(String),
}

#[derive(Debug, Default)]
pub struct Args {
    pub positionals: Vec<String>,
    /// Where the positionals are in the input.
    pub positions: Vec<usize>,
    /// What comes after `--`.
    pub rest: Vec<String>,
    options: HashMap<String, Vec<Value>>,
    /// The main name for each alias.
    names: HashMap<String, String>,
}

enum Token<'t> {
    Option(&'t str, Option<&'t str>),
    Positional(usize, &'t str),
    Terminator,
}

fn tokens<'t>(args: &'t [&'t str]) -> Vec<Token<'t>> {
    let mut tokens = Vec::new();
    let mut is_terminated = false;
    for (index, arg) in args.iter().enumerate() {
        let mut chars = arg.char_indices().skip(1);
        if is_terminated || !arg.starts_with('-') || *arg == "-" {
            tokens.push(Token::Positional(index, arg));
        } else if *arg == "--" {
            is_terminated = true;
            tokens.push(Token::Terminator);
        } else if let Some(option) = arg.strip_prefix("--") {
            tokens.push(match option.split_once('=') {
                Some((name, value)) => Token::Option(name, Some(value)),
                None => Token::Option(option, None),
            });
        } else if arg.as_bytes().get(2) == Some(&b'=') && arg.as_bytes()[1].is_ascii_alphabetic() {
            tokens.push(Token::Option(&arg[1..2], Some(&arg[3..])));
        } else {
            // `-abc` is short for `-a -b -c`.
            let names = chars.by_ref();
            tokens
                .extend(names.map(|(start, char)| {
                    Token::Option(&arg[start..start + char.len_utf8()], None)
                }));
        }
    }
    tokens
}

pub fn parse(args: &[&str], options: Options) -> Args {
    let mut parsed = Args::default();
    let mut strings: HashSet<&str> = options.strings.iter().copied().collect();
    let mut booleans: HashSet<&str> = options.booleans.iter().copied().collect();
    for (name, aliases) in options.aliases {
        let names = || aliases.iter().chain([name]);
        for kind in [&mut strings, &mut booleans] {
            if names().any(|name| kind.contains(name)) {
                kind.extend(names());
            }
        }
        for alias in names() {
            parsed.names.insert(alias.to_string(), name.to_string());
        }
    }

    let tokens = tokens(args);
    let mut tokens = tokens.iter().peekable();
    let mut is_terminated = false;
    while let Some(token) = tokens.next() {
        match *token {
            Token::Terminator => is_terminated = true,
            Token::Positional(index, _) if options.stops_early => {
                let rest = args.iter().enumerate().skip(index);
                for (index, arg) in rest {
                    parsed.positionals.push(arg.to_string());
                    parsed.positions.push(index);
                }
                break;
            }
            Token::Positional(_, value) if is_terminated && options.keeps_rest => {
                parsed.rest.push(value.to_string());
            }
            Token::Positional(index, value) => {
                parsed.positionals.push(value.to_string());
                parsed.positions.push(index);
            }
            Token::Option(name, None) if name.starts_with("no-") => {
                parsed.set(&name[3..], Value::Flag(false));
            }
            Token::Option(name, value) if booleans.contains(name) => {
                parsed.set(name, Value::Flag(value != Some("false")));
            }
            Token::Option(name, Some(value)) => parsed.set(name, Value::Text(value.to_string())),
            Token::Option(name, None) => {
                let is_string = strings.contains(name);
                let next = match tokens.peek() {
                    Some(Token::Positional(_, value))
                        if is_string || !options.is_boolean_default =>
                    {
                        Some(value.to_string())
                    }
                    _ => None,
                };
                if next.is_some() {
                    tokens.next();
                }
                let missing = match is_string {
                    true => Value::Text(String::new()),
                    false => Value::Flag(true),
                };
                parsed.set(name, next.map_or(missing, Value::Text));
            }
        }
    }
    parsed
}

impl Args {
    fn set(&mut self, name: &str, value: Value) {
        let name = self.names.get(name).map_or(name, String::as_str);
        let values = self.options.entry(name.to_string()).or_default();
        if !(value == Value::Flag(true) && *values == [Value::Flag(true)]) {
            values.push(value);
        }
    }

    fn values(&self, name: &str) -> &[Value] {
        let name = self.names.get(name).map_or(name, String::as_str);
        self.options.get(name).map_or(&[], Vec::as_slice)
    }

    /// Whether the option is there, and not turned off.
    pub fn has(&self, name: &str) -> bool {
        match self.values(name) {
            [] | [Value::Flag(false)] => false,
            [Value::Text(value)] => !value.is_empty(),
            _ => true,
        }
    }

    /// Whether the option is there at all, such as `--eval ""`.
    pub fn is_given(&self, name: &str) -> bool {
        !self.values(name).is_empty()
    }

    /// The values of an option that can be repeated.
    pub fn all(&self, name: &str) -> impl DoubleEndedIterator<Item = &str> {
        self.values(name).iter().filter_map(|value| match value {
            Value::Text(value) if !value.is_empty() => Some(value.as_str()),
            _ => None,
        })
    }

    /// The values of options such as `--entry.name file`.
    pub fn nested(&self, name: &str) -> Vec<&str> {
        let options = self.options.keys().filter(|option| is_below(option, name));
        let mut options: Vec<&String> = options.collect();
        options.sort();
        let values = options.into_iter().flat_map(|option| self.all(option));
        values.collect()
    }

    pub fn has_nested(&self, name: &str) -> bool {
        self.options.keys().any(|option| is_below(option, name))
    }

    /// The last value of an option.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.all(name).next_back()
    }
}

fn is_below(option: &str, name: &str) -> bool {
    let rest = option.strip_prefix(name);
    rest.is_some_and(|rest| rest.starts_with('.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all<'a>(args: &'a Args, name: &str) -> Vec<&'a str> {
        args.all(name).collect()
    }

    #[test]
    fn reads_positionals() {
        let options = Options::default();
        assert_eq!(parse(&["a", "b"], options).positionals, ["a", "b"]);
        assert_eq!(parse(&["a", "--flag", "b"], options).positionals, ["a"]);
        let args = ["--package", "exec", "-qr", "exec", "cli", "--", "node"];
        let options = Options {
            booleans: &["q", "r"],
            keeps_rest: true,
            ..options
        };
        let parsed = parse(&args, options);
        assert_eq!(parsed.positionals, ["exec", "cli"]);
        assert_eq!(parsed.positions, [3, 4]);
        assert_eq!(parsed.rest, ["node"]);
        assert_eq!(parsed.get("package"), Some("exec"));
        assert!(parsed.has("q") && parsed.has("r"));
    }

    #[test]
    fn reads_values() {
        let parsed = parse(&["-abc"], Options::default());
        assert!(["a", "b", "c"].iter().all(|name| parsed.has(name)));
        let aliases: &[(&str, &[&str])] = &[("plugin", &["p"])];
        let options = Options {
            aliases,
            ..Options::default()
        };
        for args in [&["-p=a"][..], &["-p", "a"], &["--plugin=a"]] {
            let parsed = parse(args, options);
            assert_eq!(parsed.get("p"), Some("a"));
            assert_eq!(parsed.get("plugin"), Some("a"));
        }
        let parsed = parse(&["--plugin=a", "-p", "b", "c"], options);
        assert_eq!(all(&parsed, "plugin"), ["a", "b"]);
        assert_eq!(parsed.positionals, ["c"]);
        let parsed = parse(&["--coverage.provider=v8"], options);
        assert_eq!(parsed.get("coverage.provider"), Some("v8"));
    }

    #[test]
    fn reads_declared_options() {
        let options = Options {
            strings: &["cwd"],
            booleans: &["quiet"],
            ..Options::default()
        };
        let parsed = parse(&["--cwd"], options);
        assert!(parsed.is_given("cwd") && !parsed.has("cwd"));
        let parsed = parse(&["--quiet", "x"], options);
        assert!(parsed.has("quiet"));
        assert_eq!(parsed.positionals, ["x"]);
        assert!(!parse(&["--quiet=false"], options).has("quiet"));
        assert!(!parse(&[], options).is_given("quiet"));
        let options = Options {
            is_boolean_default: true,
            ..options
        };
        let parsed = parse(&["--other", "x", "--cwd", "y"], options);
        assert_eq!(parsed.positionals, ["x"]);
        assert_eq!(parsed.get("cwd"), Some("y"));
    }

    #[test]
    fn reads_negations() {
        let parsed = parse(&["--no-install", "pkg"], Options::default());
        assert!(parsed.is_given("install") && !parsed.has("install"));
        assert_eq!(parsed.positionals, ["pkg"]);
        assert!(parse(&["--no"], Options::default()).has("no"));
    }

    #[test]
    fn ends_options() {
        let args = ["--no", "--", "pkg", "--edit"];
        let options = Options {
            booleans: &["no"],
            ..Options::default()
        };
        assert_eq!(parse(&args, options).positionals, ["pkg", "--edit"]);
        let options = Options {
            stops_early: true,
            ..Options::default()
        };
        let parsed = parse(&["-r=a", "x.js", "-r", "b"], options);
        assert_eq!(all(&parsed, "r"), ["a"]);
        assert_eq!(parsed.positionals, ["x.js", "-r", "b"]);
        assert_eq!(parsed.positions, [1, 2, 3]);
    }
}
