//! Finds the code of Astro components.

use std::sync::LazyLock;

use regex::Regex;

use super::{
    markup::{blocks, join_parts, scripts, FRONTMATTER},
    styles,
};

pub fn compile(text: &str) -> String {
    static PROPS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?:^|[\s;])(?:interface|type)\s+Props\b").unwrap());
    let frontmatter = FRONTMATTER.captures(text);
    let end = frontmatter.as_ref().map_or(0, |found| found[0].len());
    let mut code = frontmatter.map_or(String::new(), |found| found[1].to_string());
    // Astro reads the type of the properties.
    if PROPS.is_match(&code) && text.contains("Astro.props") {
        code += "\ntype __knip_astro_props = Props;";
    }
    let template = &text[end..];
    let parts = [
        code,
        scripts(template),
        bundled_scripts(template),
        styles::in_markup(template),
    ];
    join_parts(parts, "\n")
}

/// Astro only bundles scripts that have no other attribute than `src`.
fn bundled_scripts(template: &str) -> String {
    static SRC: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"\A\s+src\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'>{`][^\s"'>]*))\s*\z"#).unwrap()
    });
    let imports = blocks(template)
        .into_iter()
        .filter_map(|(tag, attributes)| {
            let found = SRC.captures(attributes).filter(|_| tag == "script")?;
            let src = found.iter().skip(1).flatten().next()?.as_str();
            let is_local = !src.is_empty() && !src.starts_with("//");
            is_local.then(|| format!("import {};", serde_json::json!(src)))
        });
    imports.collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_code() {
        let source = "---\ninterface Props { a: B }\nconst { a } = Astro.props;\n---
<script>import './a'</script><script src=\"./b.ts\"></script>
<script src=\"./no.ts\" is:inline></script><script src={c} /><script src='//d.e/f.js' />";
        let expected = "interface Props { a: B }\nconst { a } = Astro.props;
type __knip_astro_props = Props;\nimport './a'\nimport \"./b.ts\";";
        assert_eq!(compile(source), expected);
    }
}
