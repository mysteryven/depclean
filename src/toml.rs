//! Reads TOML. See https://toml.io/en/v1.0.0. It accepts more than that allows,
//! and dates are strings.

use serde_json::{Map, Value};

/// This guards against values that are too deep.
const MAX_DEPTH: usize = 64;

pub fn parse(source: &str) -> Option<Value> {
    let source = source.trim_start_matches('\u{feff}');
    let mut parser = Parser { rest: source };
    let mut root = Map::new();
    let mut table: Vec<String> = Vec::new();
    loop {
        parser.skip_lines();
        if parser.rest.is_empty() {
            return Some(Value::Object(root));
        }
        if parser.take("[") {
            let is_list = parser.take("[");
            table = parser.key()?;
            if !parser.take("]") || (is_list && !parser.take("]")) {
                return None;
            }
            match is_list {
                true => {
                    let (name, parents) = table.split_last()?;
                    let items = find(&mut root, parents)?.entry(name);
                    let items = items.or_insert_with(|| Value::Array(Vec::new()));
                    items.as_array_mut()?.push(Value::Object(Map::new()));
                }
                false => drop(find(&mut root, &table)?),
            }
        } else {
            let (key, value) = parser.entry(MAX_DEPTH)?;
            insert(find(&mut root, &table)?, &key, value)?;
        }
        parser.skip_spaces();
        if !parser.rest.is_empty() && !parser.rest.starts_with(['\n', '\r']) {
            return None;
        }
    }
}

/// The table at a path, which is the last one of a list.
fn find<'m>(
    root: &'m mut Map<String, Value>,
    path: &[String],
) -> Option<&'m mut Map<String, Value>> {
    path.iter().try_fold(root, |table, name| {
        let value = table
            .entry(name)
            .or_insert_with(|| Value::Object(Map::new()));
        match value {
            Value::Array(items) => items.last_mut()?.as_object_mut(),
            value => value.as_object_mut(),
        }
    })
}

fn insert(table: &mut Map<String, Value>, key: &[String], value: Value) -> Option<()> {
    let (name, parents) = key.split_last()?;
    find(table, parents)?.insert(name.clone(), value);
    Some(())
}

struct Parser<'s> {
    rest: &'s str,
}

impl<'s> Parser<'s> {
    fn take(&mut self, start: &str) -> bool {
        let rest = self.rest.strip_prefix(start);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    fn take_while(&mut self, is_part: impl Fn(char) -> bool) -> &'s str {
        let end = self.rest.find(|char| !is_part(char));
        let (taken, rest) = self.rest.split_at(end.unwrap_or(self.rest.len()));
        self.rest = rest;
        taken
    }

    fn skip_spaces(&mut self) {
        self.take_while(|char| matches!(char, ' ' | '\t'));
        if self.rest.starts_with('#') {
            self.take_while(|char| char != '\n');
        }
    }

    fn skip_lines(&mut self) {
        while {
            self.skip_spaces();
            !self.take_while(char::is_whitespace).is_empty()
        } {}
    }

    /// The parts of a key such as `a."b.c"`.
    fn key(&mut self) -> Option<Vec<String>> {
        let mut parts = Vec::new();
        loop {
            self.skip_spaces();
            parts.push(match self.rest.chars().next()? {
                '"' | '\'' => self.string()?,
                _ => {
                    let is_bare = |char: char| char.is_alphanumeric() || matches!(char, '-' | '_');
                    let name = self.take_while(is_bare);
                    (!name.is_empty()).then(|| name.to_string())?
                }
            });
            self.skip_spaces();
            if !self.take(".") {
                return Some(parts);
            }
        }
    }

    fn entry(&mut self, depth: usize) -> Option<(Vec<String>, Value)> {
        let key = self.key()?;
        if !self.take("=") {
            return None;
        }
        self.skip_spaces();
        Some((key, self.value(depth)?))
    }

    fn value(&mut self, depth: usize) -> Option<Value> {
        let depth = depth.checked_sub(1)?;
        match self.rest.chars().next()? {
            '"' | '\'' => self.string().map(Value::String),
            '[' => {
                self.take("[");
                let mut items = Vec::new();
                loop {
                    self.skip_lines();
                    if self.take("]") {
                        return Some(Value::Array(items));
                    }
                    items.push(self.value(depth)?);
                    self.skip_lines();
                    if !self.take(",") && !self.rest.starts_with(']') {
                        return None;
                    }
                }
            }
            '{' => {
                self.take("{");
                let mut table = Map::new();
                loop {
                    self.skip_lines();
                    if self.take("}") {
                        return Some(Value::Object(table));
                    }
                    let (key, value) = self.entry(depth)?;
                    insert(&mut table, &key, value)?;
                    self.skip_lines();
                    if !self.take(",") && !self.rest.starts_with('}') {
                        return None;
                    }
                }
            }
            _ => {
                let is_part = |char| !matches!(char, ',' | ']' | '}' | '#' | '\n' | '\r');
                let text = self.take_while(is_part).trim_end();
                let number = text.replace('_', "");
                let number = number.trim_start_matches('+');
                Some(match text {
                    "" => return None,
                    "true" => Value::Bool(true),
                    "false" => Value::Bool(false),
                    _ => match (number.parse::<i64>(), number.parse::<f64>()) {
                        (Ok(number), _) => number.into(),
                        (_, Ok(number)) => number.into(),
                        _ => text.into(),
                    },
                })
            }
        }
    }

    fn string(&mut self) -> Option<String> {
        let quote = &self.rest[..1];
        let is_literal = quote == "'";
        let long = quote.repeat(3);
        if self.take(&long) {
            // The first line can be empty.
            let _ = self.take("\n") || self.take("\r\n");
            let mut end = find_end(self.rest, &long, is_literal)?;
            // Up to two more quotes are a part of the text.
            end += self.rest[end + 3..]
                .chars()
                .take(2)
                .take_while(|char| quote.starts_with(*char))
                .count();
            let text = &self.rest[..end];
            self.rest = &self.rest[end + 3..];
            return match is_literal {
                true => Some(text.to_string()),
                false => unescape(text),
            };
        }
        self.take(quote);
        let end = find_end(self.rest, quote, is_literal)?;
        let text = &self.rest[..end];
        self.rest = &self.rest[end + 1..];
        match text.contains('\n') {
            true => None,
            false if is_literal => Some(text.to_string()),
            false => unescape(text),
        }
    }
}

fn find_end(text: &str, quote: &str, is_literal: bool) -> Option<usize> {
    let mut is_escaped = false;
    let mut ends = text.char_indices().filter(|(index, char)| {
        let is_end = !is_escaped && text[*index..].starts_with(quote);
        is_escaped = !is_literal && !is_escaped && *char == '\\';
        is_end
    });
    ends.next().map(|(index, _)| index)
}

fn unescape(text: &str) -> Option<String> {
    let mut unescaped = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('\\') {
        unescaped.push_str(&rest[..start]);
        rest = &rest[start + 1..];
        let char = rest.chars().next()?;
        let digits = match char {
            'x' => 2,
            'u' => 4,
            'U' => 8,
            _ => 0,
        };
        if char.is_whitespace() {
            // A backslash at the end of a line removes the space after it.
            rest = rest.trim_start();
            continue;
        }
        rest = &rest[char.len_utf8()..];
        unescaped.push(match char {
            'b' => '\u{8}',
            't' => '\t',
            'n' => '\n',
            'f' => '\u{c}',
            'r' => '\r',
            'e' => '\u{1b}',
            '"' | '\\' => char,
            _ if digits > 0 => {
                let code = u32::from_str_radix(rest.get(..digits)?, 16).ok()?;
                rest = &rest[digits..];
                char::from_u32(code)?
            }
            _ => return None,
        });
    }
    unescaped.push_str(rest);
    Some(unescaped)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn values() {
        let source = r##"
            a = "b # \"c\" \u00e9" # d
            e."f.g".h = [ 1_000, 2.5, true, # i
              'j\k', ]
            l = { m = "n", o.p = [] }
            q = 1979-05-27 07:32:00
            r = """
one \
   two""""
            s = '''t''u'''
        "##;
        let expected = json!({
            "a": "b # \"c\" é",
            "e": { "f.g": { "h": [1000, 2.5, true, "j\\k"] } },
            "l": { "m": "n", "o": { "p": [] } },
            "q": "1979-05-27 07:32:00",
            "r": "one two\"",
            "s": "t''u",
        });
        assert_eq!(parse(source), Some(expected));
    }

    #[test]
    fn tables() {
        let source = "a = 1\r\n[b.c]\nd = 2\n[[e]]\nf = 3\n[e.g]\nh = 4\n[[e]]\n[b]\ni = 5";
        let expected = json!({
            "a": 1,
            "b": { "c": { "d": 2 }, "i": 5 },
            "e": [{ "f": 3, "g": { "h": 4 } }, {}],
        });
        assert_eq!(parse(source), Some(expected));
    }

    #[test]
    fn invalid() {
        for source in ["a", "a =", "a = \"b", "[a", "a = [1", "a.b = 1\na = { b = "] {
            assert_eq!(parse(source), None, "{source}");
        }
        assert_eq!(parse(&format!("a = {}", "[".repeat(100_000))), None);
    }
}
