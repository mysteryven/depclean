//! Finds scripts, styles and imports in files that are mostly markup.

use std::sync::LazyLock;

use regex::Regex;

/// What can be in a tag besides its name. A quoted `>` doesn't end it.
macro_rules! attributes {
    () => {
        r#"(?:[^>"']|"[^"]*"|'[^']*')*"#
    };
}

pub static SCRIPT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        // A tag that ends with `/>` has no content.
        r#"(?is)<script(|\s|[\s/]"#,
        attributes!(),
        r#"(?:[^>"'/]|"[^"]*"|'[^']*'))>(.*?)</script>"#
    ))
    .unwrap()
});

pub static STYLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r#"(?is)<style((?:(?:[^0-9a-z_\->"']|"[^"]*"|'[^']*')"#,
        attributes!(),
        r#")?)>(.*?)</style>"#
    ))
    .unwrap()
});

pub static FRONTMATTER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)\A---\r?\n(.*?)\r?\n---").unwrap());

/// Whether `import` at `start` is a word of its own, and not a property.
pub fn is_import(text: &str, start: usize) -> bool {
    let is_part = |char: char| is_word(char) || matches!(char, '.' | '$' | '#');
    !text[..start].ends_with(is_part) && text[start..].starts_with("import")
}

pub fn is_word(char: char) -> bool {
    char.is_ascii_alphanumeric() || char == '_'
}

/// The `import` or `import()` at the start of the text.
pub fn import_at(text: &str) -> Option<&str> {
    static STATIC: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"\A[^'"]+['"][^'"]+['"]"#).unwrap());
    static DYNAMIC: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"\A\s*\(\s*['"][^'"]+['"][^)]*\)"#).unwrap());
    let rest = text.strip_prefix("import")?;
    let regex = match rest.trim_start().chars().next()? {
        '.' => return None,
        '(' => &DYNAMIC,
        _ if rest.starts_with(is_word) => return None,
        _ => &STATIC,
    };
    let found = regex.find(rest)?;
    Some(&text[.."import".len() + found.end()])
}

pub fn imports(text: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(start) = text[at..].find("import").map(|start| at + start) {
        let import = is_import(text, start).then_some(&text[start..]);
        let import = import.and_then(import_at);
        at = start + import.map_or("import".len(), str::len);
        found.extend(import);
    }
    found
}

fn captures<'t>(regex: &Regex, text: &'t str) -> Vec<(&'t str, &'t str)> {
    let found = regex.captures_iter(text).map(|found| {
        let (_, [attributes, body]) = found.extract();
        (attributes, body)
    });
    found.collect()
}

/// The code of all scripts.
pub fn scripts(text: &str) -> String {
    let scripts = captures(&SCRIPT, text).into_iter().map(|(_, body)| body);
    let scripts: Vec<&str> = scripts.filter(|body| !body.is_empty()).collect();
    scripts.join(";\n")
}

/// Only the imports of all scripts.
pub fn script_imports(text: &str) -> String {
    static COMMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)/\*.*?\*/").unwrap());
    static LINE_COMMENT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?m)^[ \t]*//.*$").unwrap());
    let mut found = Vec::new();
    for (_, body) in captures(&SCRIPT, text) {
        let body = COMMENT.replace_all(body, "");
        let body = LINE_COMMENT.replace_all(&body, "");
        found.extend(imports(&body).into_iter().map(String::from));
    }
    found.join(";\n")
}

/// The attributes and content of all styles.
pub fn styles(text: &str) -> Vec<(&str, &str)> {
    captures(&STYLE, text)
}

pub fn style_language(attributes: &str) -> Option<String> {
    static LANG: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?i)\blang\s*=\s*["']([^"']+)["']"#).unwrap());
    Some(LANG.captures(attributes)?[1].to_lowercase())
}

/// The scripts and styles outside of comments, with their attributes.
pub fn blocks(text: &str) -> Vec<(&'static str, &str)> {
    static BLOCK: LazyLock<Regex> = LazyLock::new(|| {
        let block = |tag: &str| {
            let attributes = concat!(r"((?:[\s/]", attributes!(), "?)??)");
            format!(r"<{tag}{attributes}(?:/>|>.*?</{tag}\s*>)")
        };
        let blocks = [block("script"), block("style")].join("|");
        Regex::new(&format!("(?s)<!--.*?-->|{blocks}")).unwrap()
    });
    let found = BLOCK.captures_iter(text).filter_map(|found| {
        let get = |index, name| Some((name, found.get(index)?.as_str()));
        get(1, "script").or_else(|| get(2, "style"))
    });
    found.collect()
}

/// Joins the parts that aren't empty.
pub fn join_parts(parts: impl IntoIterator<Item = String>, separator: &str) -> String {
    let parts = parts.into_iter().filter(|part| !part.is_empty());
    parts.collect::<Vec<_>>().join(separator)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_scripts() {
        let source = "<SCRIPT>a</SCRIPT>
<script
  setup>b</script>
<script-list>no</script-list>
<script type=\"application/json\" set:html={data} />
<script generic=\"T extends Record<string, unknown>\">c</script>
<script>d</script>";
        assert_eq!(scripts(source), "a;\nb;\nc;\nd");
    }

    #[test]
    fn finds_imports_in_scripts() {
        let find = |script: &str| script_imports(&format!("<script lang=\"ts\">{script}</script>"));
        let kept = [
            "import './side-effect.css'",
            "import { a, b } from './named'",
            "import * as ns from \"./namespace\"",
            "import('./lazy')",
        ];
        assert_eq!(find(&kept.join("\n")), kept.join(";\n"));
        assert_eq!(
            find("import A from './a'\nlet b = ['important', 'x']"),
            "import A from './a'"
        );
        assert_eq!(
            find("a.import('./no')\n// import './no'\nimport.meta.url\nimport './a'"),
            "import './a'"
        );
    }

    #[test]
    fn finds_blocks() {
        let source = "<!-- <script src=\"a\"/> --><script src=\"b\"/><style src='c'>d</style>";
        assert_eq!(
            blocks(source),
            [("script", " src=\"b\""), ("style", " src='c'")]
        );
    }
}
