//! Finds the imports of MDX.

use std::sync::LazyLock;

use regex::Regex;

use super::markup::{imports, FRONTMATTER};

/// Removes examples, which can have imports too.
fn without_code(text: &str) -> String {
    static BLOCK: LazyLock<Regex> = LazyLock::new(|| Regex::new("(?s)```.*?```").unwrap());
    static INLINE: LazyLock<Regex> = LazyLock::new(|| Regex::new("`[^`]+`").unwrap());
    let text = BLOCK.replace_all(text, "");
    INLINE.replace_all(&text, "").into_owned()
}

pub fn compile(text: &str) -> String {
    static IMPORT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?m)^import[^'"]+['"][^'"]+['"]"#).unwrap());
    static RE_EXPORT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?m)^export\s*\{([^}]*)\}\s*from\s*(['"][^'"]+['"])"#).unwrap()
    });
    static ALIAS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+as\s+[\w$]+").unwrap());
    static DEFAULT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bdefault\b").unwrap());
    let source = without_code(&FRONTMATTER.replace(text, ""));
    let found = IMPORT.find_iter(&source);
    let mut found: Vec<String> = found.map(|found| found.as_str().to_string()).collect();
    for re_export in RE_EXPORT.captures_iter(&source) {
        let names = ALIAS.replace_all(&re_export[1], "");
        let names = DEFAULT.replace(&names, "default as _");
        found.push(format!("import {{{names}}} from {}", &re_export[2]));
    }
    found.join("\n")
}

/// Astro can also have the layout in the frontmatter.
pub fn compile_for_astro(text: &str) -> String {
    static LAYOUT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?i)layout:\s*["']([^"']+)["']"#).unwrap());
    let source = without_code(text);
    let mut found: Vec<String> = imports(&source).into_iter().map(String::from).collect();
    let frontmatter = FRONTMATTER.captures(text);
    let layout = frontmatter.and_then(|found| LAYOUT.captures(found.get(1)?.as_str()));
    if let Some(layout) = layout {
        found.push(format!("import layout from \"{}\";", &layout[1]));
    }
    found.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_imports() {
        let source =
            "---\ntitle: a\n---\nimport A from './a'\n`import './no'`\n```\nimport './no'\n```
export { default as B, c as d } from './b'";
        assert_eq!(
            compile(source),
            "import A from './a'\nimport { default as _, c } from './b'"
        );
    }

    #[test]
    fn finds_layouts() {
        let source = "---\nlayout: '../a.astro'\n---\nimport './b'";
        assert_eq!(
            compile_for_astro(source),
            "import './b'\nimport layout from \"../a.astro\";"
        );
    }
}
