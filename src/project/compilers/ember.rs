//! Finds the imports of JavaScript with templates of Ember in it. The rest of the
//! code isn't valid without the templates, so it's left out.

use std::sync::LazyLock;

use regex::Regex;

static STATEMENT: LazyLock<Regex> = LazyLock::new(|| {
    let string = r#""(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'"#;
    let skipped =
        format!(r"//[^\r\n]*|/\*.*?\*/|{string}|`(?:\\.|[^`\\])*`|<template[^>]*>.*?</template>");
    let import =
        r#"\bimport\b\s*(?:\(\s*['"][^'"]+['"][^)]*\)|[^'"(.][^'"]*['"][^'"]+['"]|['"][^'"]+['"])"#;
    let export =
        r#"\bexport\s+(?:type\s+)?(?:\*(?:\s+as\s+\w+)?|\{[^}]*\})\s+from\s*['"][^'"]+['"]"#;
    let import_sync = r#"\bimportSync\s*\(\s*['"][^'"]+['"]\s*\)"#;
    Regex::new(&format!(
        "(?s){skipped}|(?P<used>{import}|{export}|{import_sync})"
    ))
    .unwrap()
});

pub fn compile(text: &str) -> String {
    let statements = STATEMENT.captures_iter(text);
    let used = statements.filter_map(|statement| Some(statement.name("used")?.as_str()));
    used.collect::<Vec<_>>().join(";\n")
}

#[cfg(test)]
mod tests {
    use super::compile;

    #[test]
    fn finds_statements_outside_of_templates() {
        let source = "import a, { b } from 'a';
            import 'c'; // import 'd';
            const e = await import('e'); const text = \"import 'f'\";
            <template>import 'g' {{a}}</template>
            export { h } from './h';
            importSync('../i');";
        let expected = "import a, { b } from 'a';\nimport 'c';\nimport('e');\n\
            export { h } from './h';\nimportSync('../i')";
        assert_eq!(compile(source), expected);
    }
}
