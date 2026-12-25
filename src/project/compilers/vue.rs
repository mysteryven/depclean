//! Finds the code of Vue components.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::json;

use super::{
    markup::{blocks, join_parts, scripts},
    styles,
};

pub fn compile(text: &str) -> String {
    let parts = [scripts(text), sources(text), styles::in_markup(text)];
    join_parts(parts, ";\n")
}

/// The files that `src` names. A script from a file is what the component exports.
pub fn sources(text: &str) -> String {
    let imports = blocks(text).into_iter().filter_map(|(tag, attributes)| {
        let name = json!(source(attributes)?);
        Some(match tag {
            "script" => format!(
                "import _sfc_main from {name};\nexport * from {name};\nexport default _sfc_main;"
            ),
            _ => format!("import {name};"),
        })
    });
    imports.collect::<Vec<_>>().join("\n")
}

fn source(attributes: &str) -> Option<&str> {
    static ATTRIBUTE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"([^\s=/>]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'>]+)))?"#).unwrap()
    });
    let mut attributes = ATTRIBUTE.captures_iter(attributes);
    let src = attributes.find(|found| &found[1] == "src")?;
    let value = src.iter().skip(2).flatten().next()?.as_str();
    (!value.is_empty()).then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_code() {
        let source = "<template><script-list /></template>
<script setup>import './a'</script><style lang=\"less\">@import 'c';</style>
<style src=\"./b.css\" lang=\"css\" />";
        let expected = "import './a';\nimport \"./b.css\";;\nimport _$0 from './c.less';";
        assert_eq!(compile(source), expected);
        assert_eq!(
            sources("<script data-src=\"a\" src='./b.ts'></script>"),
            "import _sfc_main from \"./b.ts\";\nexport * from \"./b.ts\";\nexport default _sfc_main;"
        );
    }
}
