//! Finds the imports of Svelte components.

use std::sync::LazyLock;

use regex::Regex;

use super::{
    markup::{is_import, join_parts, script_imports, SCRIPT, STYLE},
    styles,
};

pub fn compile(text: &str) -> String {
    let parts = [
        script_imports(text),
        template_imports(text),
        styles::in_markup(text),
    ];
    join_parts(parts, ";\n")
}

/// Finds `import()` in the expressions outside of scripts.
fn template_imports(text: &str) -> String {
    static COMMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new("(?s)<!--.*?-->").unwrap());
    static EXPRESSION: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\{(?:[^{}]|\{(?:[^{}]|\{[^{}]*\})*\})*\}").unwrap());
    // A template can have a `$`, but not `${`.
    const STRING: &str = concat!(
        r#""(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'"#,
        r"|`(?:\\.|[^`\\$]|\$+(?:\\.|[^`\\${]))*\$*`"
    );
    static SKIPPED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(r"(?s){STRING}|//[^\r\n]*|/\*.*?(?:\*/|\z)")).unwrap()
    });
    static IMPORT: LazyLock<Regex> = LazyLock::new(|| {
        let space = r"(?:\s|//[^\r\n]*(?:[\r\n]|\z)|/\*.*?(?:\*/|\z))*";
        Regex::new(&format!(r"(?s)\Aimport{space}\({space}(?:{STRING})[^)]*\)")).unwrap()
    });
    let template = SCRIPT.replace_all(text, "");
    let template = STYLE.replace_all(&template, "");
    let template = COMMENT.replace_all(&template, "");
    let mut found = Vec::new();
    for expression in EXPRESSION.find_iter(&template) {
        let expression = expression.as_str();
        if !expression.contains("import") {
            continue;
        }
        let skipped: Vec<_> = SKIPPED
            .find_iter(expression)
            .map(|found| found.range())
            .collect();
        for (start, _) in expression.match_indices("import") {
            let is_code = !skipped.iter().any(|range| range.contains(&start));
            if is_code && is_import(expression, start) {
                let import = IMPORT.find(&expression[start..]);
                found.extend(import.map(|import| import.as_str().to_string()));
            }
        }
    }
    found.join(";\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_imports_in_templates() {
        let source = "<script>import A from './a'</script>
{#await import(/* b */ './b') then { default: B }}<B />{/await}
<!-- {import('./no')} -->
<a on:click={() => { import(`./c$`) }}>{\"import('./no')\"}</a>
<style lang=\"scss\">@use 'd.css';</style>";
        let expected = [
            "import A from './a'",
            "import(/* b */ './b')",
            "import(`./c$`)",
            "import _$0 from './d.css';\nimport _$1 from './_d.css';",
        ];
        assert_eq!(compile(source), expected.join(";\n"));
    }
}
