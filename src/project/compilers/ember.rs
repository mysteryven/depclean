//! Finds the imports of Ember's modules with `<template>`.

use std::sync::LazyLock;

use regex::Regex;

use super::markup::{import_at, is_import, is_word};

pub fn compile(text: &str) -> String {
    static SKIPPED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r#"(?s)\A(?://[^\r\n]*|/\*.*?\*/|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'"#,
            r"|`(?:\\.|[^`\\])*`|<template>.*?</template>)"
        ))
        .unwrap()
    });
    static RE_EXPORT: LazyLock<Regex> = LazyLock::new(|| {
        let names = r"(?:\*(?:\s+as\s+\w+)?|\{[^}]*\})";
        let text = format!(r#"\Aexport\s+(?:type\s+)?{names}\s+from\s*['"][^'"]+['"]"#);
        Regex::new(&text).unwrap()
    });
    static IMPORT_SYNC: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"\AimportSync(\s*\(\s*['"][^'"]+['"]\s*\))"#).unwrap());
    let mut found = Vec::new();
    let mut at = 0;
    let starts = ['/', '"', '\'', '`', '<', 'i', 'e'];
    while let Some(start) = text[at..].find(starts).map(|start| at + start) {
        let rest = &text[start..];
        let is_name = text[..start].ends_with(|char| is_word(char) || char == '$');
        at = start + 1;
        if is_import(text, start) {
            if let Some(import) = import_at(rest) {
                found.push(import.to_string());
                at = start + import.len();
                continue;
            }
        }
        if let Some(import) = IMPORT_SYNC.captures(rest) {
            if !is_name && !text[..start].ends_with('.') {
                // It loads the module like `import()`.
                found.push(format!("import{}", &import[1]));
                at = start + import[0].len();
            }
        } else if let Some(export) = RE_EXPORT.find(rest) {
            if !text[..start].ends_with(is_word) {
                found.push(export.as_str().to_string());
                at = start + export.end();
            }
        } else if let Some(skipped) = SKIPPED.find(rest) {
            at = start + skipped.end();
        }
    }
    found.join(";\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_imports_and_exports() {
        let source = "
    import type { Signature } from './signature';
    // A <template> example: import Missing from 'line-comment';
    const single = '<template> import Missing from \"single-string\"';
    const sync = importSync('./sync');
    const member = macros.importSync('member-call');
    export { formatFruit } from './format-fruit';
    export type { Fruit } from './types';
    export default class FruitCard {
      <template>import Missing from 'template-text'; {{! export * from 'no'; }}</template>
    }
    const load = () => import('./lazy');";
        let expected = [
            "import type { Signature } from './signature'",
            "import('./sync')",
            "export { formatFruit } from './format-fruit'",
            "export type { Fruit } from './types'",
            "import('./lazy')",
        ];
        assert_eq!(compile(source), expected.join(";\n"));
    }
}
