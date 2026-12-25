//! Finds the scripts and stylesheets of a page.

use std::{collections::HashMap, sync::LazyLock};

use regex::{Captures, Regex};

/// Elements with text that isn't markup.
const RAW: &[&str] = &[
    "script", "style", "title", "textarea", "iframe", "xmp", "noembed", "noframes",
];

static TAG: LazyLock<Regex> = LazyLock::new(|| {
    let attributes = r#"((?:[^>"']|"[^"]*"|'[^']*')*)"#;
    Regex::new(&format!(
        r"(?s)<!--(?:>|.*?-->)|<([a-zA-Z][^\s/>]*){attributes}>"
    ))
    .unwrap()
});
static ATTRIBUTE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"([^\s=/>]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+)))?"#).unwrap()
});
static REFERENCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"&(?:#([0-9]+);?|#[xX]([0-9a-fA-F]+);?|(amp|lt|gt|quot|apos);)").unwrap()
});
static STYLESHEET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\.(?:css|less|sass|scss|styl|stylus|pcss|postcss|sss)(?:$|[?#])").unwrap()
});

pub fn compile(html: &str) -> String {
    let mut code = Vec::new();
    let mut start = 0;
    while let Some(tag) = TAG.captures_at(html, start) {
        start = tag.get(0).map_or(html.len(), |tag| tag.end());
        let Some(name) = tag.get(1).map(|name| name.as_str().to_lowercase()) else {
            continue;
        };
        let mut text = "";
        if RAW.contains(&name.as_str()) {
            let rest = &html[start..];
            let end = find_end(rest, &name);
            text = &rest[..end];
            start += end;
        }
        let attributes = read_attributes(&tag[2]);
        // Someone wants the bundler to skip it.
        if attributes.contains_key("vite-ignore") {
            continue;
        }
        let get = |name: &str| attributes.get(name).map_or("", String::as_str);
        match name.as_str() {
            "link" => {
                let path = decode_path(get("href"));
                let path = Some(path).filter(|path| STYLESHEET.is_match(path));
                let specifier = path.and_then(|path| to_specifier(&path));
                code.extend(specifier.map(|specifier| format!("import {specifier}")));
            }
            "script" => match to_specifier(get("src")) {
                // The page is an entry, so what the script exports is fine.
                Some(specifier) if get("type") == "module" => {
                    code.push(format!("export * from {specifier}"));
                }
                // It may only be there at run time.
                Some(specifier) => code.push(format!("new URL({specifier}, import.meta.url)")),
                None if get("type") == "module" => code.push(text.to_string()),
                None => {}
            },
            _ => {}
        }
    }
    code.join(";\n")
}

/// Where the closing tag starts.
fn find_end(text: &str, name: &str) -> usize {
    let mut ends = text.match_indices("</").map(|(index, _)| index);
    let end = ends.find(|index| {
        let rest = text.get(index + 2..index + 2 + name.len());
        rest.is_some_and(|rest| rest.eq_ignore_ascii_case(name))
    });
    end.unwrap_or(text.len())
}

/// The first attribute with a name counts.
fn read_attributes(text: &str) -> HashMap<String, String> {
    let mut found = HashMap::new();
    for attribute in ATTRIBUTE.captures_iter(text) {
        let mut values = (2..5).filter_map(|index| attribute.get(index));
        let value = values.next().map_or("", |value| value.as_str());
        let value = REFERENCE.replace_all(value, decode_reference);
        let name = attribute[1].to_lowercase();
        found.entry(name).or_insert_with(|| value.into_owned());
    }
    found
}

fn decode_reference(reference: &Captures) -> String {
    let code = match (reference.get(1), reference.get(2)) {
        (Some(code), _) => code.as_str().parse().ok(),
        (_, Some(code)) => u32::from_str_radix(code.as_str(), 16).ok(),
        _ => {
            let char = match &reference[3] {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                _ => '\'',
            };
            return char.to_string();
        }
    };
    let char = code.filter(|code| *code > 0).and_then(char::from_u32);
    char.unwrap_or(char::REPLACEMENT_CHARACTER).to_string()
}

/// Decodes `%20` and the like. What isn't valid stays.
fn decode_path(path: &str) -> String {
    let mut bytes = Vec::new();
    let mut rest = path.as_bytes();
    while let [byte, tail @ ..] = rest {
        let code = tail.get(..2).filter(|_| *byte == b'%');
        let code = code.and_then(|code| std::str::from_utf8(code).ok());
        match code.and_then(|code| u8::from_str_radix(code, 16).ok()) {
            Some(code) => {
                bytes.push(code);
                rest = &tail[2..];
            }
            None => {
                bytes.push(*byte);
                rest = tail;
            }
        }
    }
    String::from_utf8(bytes).unwrap_or_else(|_| path.to_string())
}

fn to_specifier(url: &str) -> Option<String> {
    if url.starts_with("//") || super::styles::has_scheme(url) {
        return None;
    }
    let path = url
        .split(['?', '#'])
        .next()
        .filter(|path| !path.is_empty())?;
    let is_path = ["/", "./", "../"]
        .iter()
        .any(|start| path.starts_with(start));
    let prefix = if is_path { "" } else { "./" };
    Some(serde_json::Value::from(format!("{prefix}{path}")).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_scripts_and_styles() {
        let cases = [
            (
                "<script type=module src=/a.ts></script>",
                r#"export * from "/a.ts""#,
            ),
            (
                r#"<SCRIPT src="a.js?b"></SCRIPT>"#,
                r#"new URL("./a.js", import.meta.url)"#,
            ),
            (
                "<script type='module'>import '<a>'</script>",
                "import '<a>'",
            ),
            (
                r#"<link rel="stylesheet" href="a%20b.css">"#,
                r#"import "./a b.css""#,
            ),
            (r#"<link rel="icon" href="a.svg">"#, ""),
            (r#"<script src="https://a.b/c.js"></script>"#, ""),
            (r#"<!-- <script src="a.js"></script> -->"#, ""),
            (r#"<title><script src="a.js"></script></title>"#, ""),
            (r#"<script vite-ignore src="a.js"></script>"#, ""),
        ];
        for (html, expected) in cases {
            assert_eq!(compile(html), expected, "{html}");
        }
    }
}
