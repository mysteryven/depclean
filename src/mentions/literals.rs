//! The strings of configuration that is code.

use std::sync::LazyLock;

use oxc_ast::ast::*;
use oxc_ast_visit::{walk, Visit};
use oxc_span::SourceType;
use regex::Regex;

use crate::scan;

/// What these options list isn't used because of it.
const EXCLUSIONS: &[&str] = &[
    "dedupe",
    "exclude",
    "external",
    "externals",
    "ignore",
    "ignoreDependencies",
    "noExternal",
    "optimizeDeps",
    "ssr",
];

/// Passes the strings and the property names of a module to `add`.
pub fn visit(source: &str, add: &mut dyn FnMut(&str)) {
    for source_type in [SourceType::tsx(), SourceType::ts()] {
        let mut texts = Vec::new();
        let read = |program: &Program| {
            let mut literals = Literals { texts: Vec::new() };
            literals.visit_program(program);
            literals.texts
        };
        let is_parsed = scan::parse(source, source_type, read)
            .map(|found| texts = found)
            .is_ok();
        if is_parsed {
            texts.iter().for_each(|text| add(text));
            return;
        }
    }
}

struct Literals {
    texts: Vec<String>,
}

impl<'a> Visit<'a> for Literals {
    fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
        let is_disabled =
            matches!(&property.value, Expression::BooleanLiteral(value) if !value.value);
        let key = property.key.static_name();
        let key = key.as_ref().and_then(|key| key.as_str());
        if is_disabled || key.is_some_and(|key| EXCLUSIONS.contains(&key)) {
            return;
        }
        self.texts.extend(key.map(String::from));
        self.visit_expression(&property.value);
    }

    fn visit_string_literal(&mut self, literal: &StringLiteral<'a>) {
        self.texts.extend(literal.value.as_str().map(String::from));
    }

    fn visit_template_literal(&mut self, template: &TemplateLiteral<'a>) {
        for quasi in &template.quasis {
            let text = quasi.value.cooked.as_ref().and_then(|text| text.as_str());
            self.texts.extend(text.map(String::from));
        }
        walk::walk_template_literal(self, template);
    }

    fn visit_import_declaration(&mut self, _: &ImportDeclaration<'a>) {}

    fn visit_export_all_declaration(&mut self, _: &ExportAllDeclaration<'a>) {}

    fn visit_export_from_declaration(&mut self, _: &ExportFromDeclaration<'a>) {}

    fn visit_ts_external_module_declaration(&mut self, _: &TSExternalModuleDeclaration<'a>) {}

    fn visit_ts_type(&mut self, _: &TSType<'a>) {}
}

/// Handles `@import "a"`, `@plugin "a"`, `url(a)` and similar.
pub fn style_imports(source: &str) -> impl Iterator<Item = &str> {
    static RULE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"@(?:import|plugin|config|reference|source|use|forward)\s+(?:\([^)]*\)\s*)?(?:url\(\s*)?['"]~?([^'"\n]+)['"]|\burl\(\s*['"]?~?([^'")\n]+)"#).unwrap()
    });
    let rules = RULE.captures_iter(source);
    rules.filter_map(|rule| Some(rule.get(1).or(rule.get(2))?.as_str()))
}
