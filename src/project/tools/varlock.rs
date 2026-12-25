//! See https://varlock.dev/guides/plugins/.

use std::path::Path;

use serde_json::Value;

use super::{is_internal, ConfigFile, Input};
use crate::{path::join, value::strings};

/// `package.json` can say where the files are.
pub fn varlock(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let paths = strings(config.get("loadPath")).into_iter();
    let paths = paths.flat_map(|path| find_files(&join(file.project.dir, path)));
    paths.map(|path| Input::config("varlock", path)).collect()
}

/// The names of these files only start with `.env`.
fn is_env(name: &str) -> bool {
    name == ".env" || name.starts_with(".env.")
}

/// A path is a file, or a directory with files.
pub fn find_files(path: &str) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(path) else {
        return vec![path.to_string()];
    };
    let names = entries.flatten().filter_map(|entry| {
        let name = entry.file_name().into_string().ok()?;
        is_env(&name).then(|| join(path, &name))
    });
    let mut files: Vec<String> = names.collect();
    files.sort_unstable();
    files
}

/// Finds the plugins of a file, and the files that it imports.
pub fn env_file(source: &str, file: &ConfigFile) -> Vec<Input> {
    // Such as `.envrc`, which is for another tool.
    if file.name().starts_with(".env") && !is_env(file.name()) {
        return Vec::new();
    }
    let header = header(source);
    let calls = find_calls(&header);
    let is_disabled = |(name, args): &(&str, Vec<String>)| {
        *name == "disable" && args.first().is_none_or(|value| value == "true")
    };
    if calls.iter().any(is_disabled) {
        return Vec::new();
    }
    let mut inputs = Vec::new();
    for (name, args) in &calls {
        let Some(path) = args.first().and_then(|value| constant(value)) else {
            continue;
        };
        let option = |key: &str| {
            let mut options = args[1..].iter().filter_map(|option| option.split_once('='));
            let value = options.find(|(name, _)| name.trim() == key);
            value.map(|(_, value)| value.trim())
        };
        let enabled = option("enabled");
        if enabled == Some("false") {
            continue;
        }
        match *name {
            "plugin" if is_internal(path) => {
                inputs.push(Input::module(path).production());
            }
            "plugin" => inputs.push(Input::package(path).production()),
            "import" if is_internal(path) => {
                let target = join(file.dir(), path);
                if Path::new(&target).exists() {
                    let files = find_files(&target).into_iter();
                    inputs.extend(files.map(|path| Input::config("varlock", path)));
                } else if enabled.is_none_or(|value| value == "true")
                    && option("allowMissing").is_none_or(|value| value == "false")
                {
                    inputs.push(Input::module(path));
                }
            }
            _ => {}
        }
    }
    inputs
}

/// The comments at the start, without those that are about the first variable.
fn header(source: &str) -> String {
    let mut lines = String::new();
    let mut block = String::new();
    for line in source.trim_start_matches('\u{feff}').lines().map(str::trim) {
        let Some(comment) = line.strip_prefix('#') else {
            if !line.is_empty() {
                return lines;
            }
            lines.push_str(&std::mem::take(&mut block));
            continue;
        };
        let comment = comment.trim_start();
        // A line such as `# ---` ends the header too.
        if ["---", "===", "***", "###"]
            .iter()
            .any(|mark| comment.starts_with(mark))
        {
            lines.push_str(&std::mem::take(&mut block));
        } else {
            block.extend([comment, "\n"]);
        }
    }
    lines + &block
}

/// Finds `@name(a, b)`, `@name=a` and `@name` in lines that start with one.
fn find_calls(text: &str) -> Vec<(&str, Vec<String>)> {
    let mut calls = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        if !rest.starts_with('@') {
            rest = rest.split_once('\n').map_or("", |(_, rest)| rest);
            continue;
        }
        // The rest of the line.
        while let Some(start) = rest.find(['@', '#', '\n']) {
            let Some(after) = rest[start..].strip_prefix('@') else {
                rest = &rest[start..];
                break;
            };
            let is_name = |char: char| char.is_ascii_alphanumeric() || char == '_';
            let end = after.find(|char| !is_name(char)).unwrap_or(after.len());
            let (name, after) = after.split_at(end);
            let next = after.trim_start_matches([' ', '\t']);
            let (args, after) = if let Some(args) = next.strip_prefix('(') {
                let Some(read) = read_arguments(args) else {
                    return calls;
                };
                read
            } else if let Some(value) = next.strip_prefix('=') {
                let end = value.find([' ', '\t', '#', '\n']).unwrap_or(value.len());
                (vec![value[..end].to_string()], &value[end..])
            } else {
                (Vec::new(), after)
            };
            calls.push((name, args));
            rest = after;
        }
        rest = rest.split_once('\n').map_or("", |(_, rest)| rest);
    }
    calls
}

/// Splits the text up to the closing parenthesis. Gives what is after it too.
fn read_arguments(text: &str) -> Option<(Vec<String>, &str)> {
    let mut args = vec![String::new()];
    let mut depth = 0;
    let mut quote = None;
    let mut is_comment = false;
    for (index, char) in text.char_indices() {
        if is_comment {
            is_comment = char != '\n';
            continue;
        }
        match char {
            _ if quote.is_some() => {
                if quote == Some(char) {
                    quote = None;
                }
            }
            '"' | '\'' | '`' => quote = Some(char),
            '#' => {
                is_comment = true;
                continue;
            }
            '(' | '[' | '{' => depth += 1,
            ')' if depth == 0 => {
                let args = args.iter().map(|arg| arg.trim().to_string());
                return Some((args.collect(), &text[index + 1..]));
            }
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                args.push(String::new());
                continue;
            }
            _ => {}
        }
        args.last_mut()?.push(char);
    }
    None
}

/// The text of a value, unless it depends on something or is a URL.
fn constant(value: &str) -> Option<&str> {
    let quoted = ['"', '\'', '`']
        .iter()
        .find_map(|quote| value.strip_prefix(*quote)?.strip_suffix(*quote));
    let text = quoted.unwrap_or(value);
    let is_plain = quoted.is_some() || !text.contains([' ', '\n', '(', ')']);
    let is_known = !text.is_empty() && !text.starts_with("//") && !text.contains(['$', ':']);
    (is_plain && is_known).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls() {
        let source = "# @a(b, c=[d, e]) text @f=true # @g()\n# see @h()\n#\n# @i('j,k', # l\n#   m)\n\n# @n(o)\nP=";
        let header = header(source);
        let found = find_calls(&header);
        let expected = [
            ("a", vec!["b", "c=[d, e]"]),
            ("f", vec!["true"]),
            ("i", vec!["'j,k'", "m"]),
        ];
        let expected = expected.map(|(name, args)| {
            let args: Vec<String> = args.into_iter().map(String::from).collect();
            (name, args)
        });
        assert_eq!(found, expected);
    }

    #[test]
    fn constants() {
        let cases = [
            ("a@1", Some("a@1")),
            ("'./a b'", Some("./a b")),
            ("a($b)", None),
            ("$a", None),
            ("https://a.b", None),
            ("", None),
        ];
        for (value, expected) in cases {
            assert_eq!(constant(value), expected, "{value}");
        }
    }
}
