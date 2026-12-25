//! Where a key is in `package.json` or a YAML file.

use super::lines::{Lines, Position};

/// The position of the key at `path`, such as `["dependencies", "react"]`.
pub fn locate(source: &str, path: &[&str]) -> Option<Position> {
    Some(position(source, find_key(source, path)?))
}

/// Like `locate` for YAML with an indentation of two spaces.
pub fn locate_in_yaml(source: &str, path: &[&str]) -> Option<Position> {
    let mut level = 0;
    let mut start = 0;
    for line in source.split_inclusive('\n') {
        let text = line.trim_start();
        let indent = line.len() - text.len();
        let is_blank = text.is_empty() || text.starts_with('#');
        level = if is_blank {
            level
        } else {
            level.min(indent / 2)
        };
        let quote = usize::from(text.starts_with(['"', '\'']));
        let rest = text
            .get(quote..)
            .and_then(|text| text.strip_prefix(path[level]));
        let is_key = rest.is_some_and(|rest| match quote {
            0 => rest.starts_with(':'),
            _ => rest.starts_with("\":") || rest.starts_with("':"),
        });
        if !is_blank && indent == 2 * level && is_key {
            level += 1;
            if level == path.len() {
                return Some(position(source, start + indent + quote));
            }
        }
        start += line.len();
    }
    None
}

/// The position of `"name": "value"`, wherever it is.
pub fn locate_pair(source: &str, name: &str, value: &str) -> Option<Position> {
    let (key, value) = (format!("\"{name}\""), format!("\"{value}\""));
    let mut keys = source.match_indices(&key);
    let (start, _) = keys.find(|(start, _)| {
        let rest = source[start + key.len()..].trim_start().strip_prefix(':');
        rest.is_some_and(|rest| rest.trim_start().starts_with(&value))
    })?;
    Some(position(source, start + 1))
}

fn position(source: &str, offset: usize) -> Position {
    Lines::new(source).position(u32::try_from(offset).unwrap_or_default())
}

fn find_key(source: &str, path: &[&str]) -> Option<usize> {
    let bytes = source.as_bytes();
    let (mut depth, mut matched, mut index) = (0, 0, 0);
    while index < bytes.len() {
        match bytes[index] {
            b'{' | b'[' => depth += 1,
            b'}' | b']' => depth -= 1,
            b'"' => {
                let start = index + 1;
                index = start;
                while index < bytes.len() && bytes[index] != b'"' {
                    index += if bytes[index] == b'\\' { 2 } else { 1 };
                }
                let is_key = source
                    .get(index + 1..)
                    .is_some_and(|rest| rest.trim_start().starts_with(':'));
                if is_key && depth <= matched {
                    matched = depth - 1;
                }
                if is_key && depth == matched + 1 && source[start..index] == *path[matched] {
                    matched = depth;
                    if matched == path.len() {
                        return Some(start);
                    }
                }
            }
            _ => {}
        }
        index += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_keys() {
        let source = r#"{ "a": { "x": [{ "b": 1 }] }, "b": "\"a", "c": { "a": 1, "b": 2 } }"#;
        let rest = |path: &[&str]| find_key(source, path).map(|start| &source[start..]);
        assert_eq!(rest(&["c", "b"]), Some("b\": 2 } }"));
        assert_eq!(rest(&["a", "b"]), None);
        assert!(rest(&["b"]).unwrap().starts_with("b\": \"\\\"a"));
    }

    #[test]
    fn finds_keys_in_yaml() {
        let source = "catalogs:\n  a:\n    x: 1\n\n  b:\n    'x': 1\ncatalog:\n  y: 1\n";
        let find = |path: &[&str]| {
            let found = locate_in_yaml(source, path)?;
            Some((found.line, found.column))
        };
        assert_eq!(find(&["catalogs", "b", "x"]), Some((6, 6)));
        assert_eq!(find(&["catalog", "y"]), Some((8, 3)));
        assert_eq!(find(&["catalog", "x"]), None);
    }
}
