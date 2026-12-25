//! Finds what a file refers to.

use std::sync::LazyLock;

use oxc_ast::ast::*;
use oxc_ast_visit::{walk, Visit};
use oxc_span::{GetSpan, SourceType};
use regex::Regex;

use super::path::is_declaration;
use crate::scan;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Import,
    /// Started or read on its own, such as `new Worker(...)`. Nothing uses what
    /// it exports.
    Entry,
}

#[derive(Default)]
pub struct Imports {
    pub found: Vec<(String, Kind)>,
    pub has_exports: bool,
}

/// Returns nothing if the code is invalid.
pub fn find(path: &str, source: &str) -> Option<Imports> {
    let source_type = SourceType::from_path(path).ok()?;
    let is_script = matches!(path.rsplit('.').next(), Some("js" | "cjs" | "mjs" | "jsx"));
    let source_type = source_type.with_jsx(is_script || source_type.is_jsx());
    let read = |program: &Program| {
        let mut finder = Finder::default();
        finder.visit_program(program);
        finder.imports.has_exports = program.body.iter().any(is_export);
        let start = program
            .body
            .first()
            .map_or(u32::MAX, |first| first.span().start);
        for comment in &program.comments {
            let text =
                &source[comment.content_span().start as usize..comment.content_span().end as usize];
            finder.read_comment(text, comment.is_line(), comment.span.end <= start);
        }
        finder.imports
    };
    let parsed = scan::parse(source, source_type, read);
    parsed
        .or_else(|error| match is_script && !is_declaration(path) {
            // Flow is mostly valid TypeScript.
            true => scan::parse(source, SourceType::ts(), read),
            false => Err(error),
        })
        .ok()
}

/// `export {}` only makes the file a module.
fn is_export(statement: &Statement) -> bool {
    match statement {
        Statement::ExportNamedDeclaration(export) => !export.specifiers.is_empty(),
        Statement::ExportFromDeclaration(export) => !export.specifiers.is_empty(),
        Statement::ExportDeclaration(_)
        | Statement::ExportDefaultDeclaration(_)
        | Statement::ExportAllDeclaration(_) => true,
        _ => false,
    }
}

#[derive(Default)]
struct Finder {
    imports: Imports,
    has_module: bool,
    has_worker: bool,
    has_child_process: bool,
}

impl Finder {
    fn add(&mut self, specifier: Option<&str>, kind: Kind) {
        if let Some(specifier) = specifier.filter(|specifier| !specifier.is_empty()) {
            self.imports.found.push((specifier.to_string(), kind));
        }
    }

    fn read_comment(&mut self, text: &str, is_line: bool, is_leading: bool) {
        static IMPORT: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r#"\bimport\(\s*['"]([^'"]+)['"]\s*\)"#).unwrap());
        static IMPORT_TAG: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r#"(?m)^[\s*]*@import\s[^'"@]*['"]([^'"]+)['"]"#).unwrap());
        static JSX: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"@jsxImportSource\s+(\S+)").unwrap());
        static REFERENCE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"^/\s*<reference\s+(?:types|path)\s*=\s*['"](.+?)['"][^/]*/>"#).unwrap()
        });
        static ENVIRONMENT: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"@(?:vitest|jest)-environment\s+(\.[\w./-]+)").unwrap());

        let mut patterns: Vec<(&Regex, Kind)> = vec![(&JSX, Kind::Import)];
        if !is_line {
            patterns.extend([(&*IMPORT, Kind::Import), (&*IMPORT_TAG, Kind::Import)]);
        } else if is_leading {
            patterns.push((&REFERENCE, Kind::Import));
        }
        if is_leading {
            patterns.push((&ENVIRONMENT, Kind::Entry));
        }
        for (pattern, kind) in patterns {
            for found in pattern.captures_iter(text) {
                self.add(found.get(1).map(|found| found.as_str()), kind);
            }
        }
    }

    fn read_call(&mut self, call: &CallExpression) {
        let first = call.arguments.first();
        let Some(specifier) = first.and_then(argument_text) else {
            // `fork(path.join(__dirname, "a.js"))`
            let is_start = matches!(
                method_name(&call.callee),
                Some("fork" | "spawn" | "spawnSync" | "execFile" | "execFileSync")
            );
            if self.has_child_process && is_start {
                self.add(first.and_then(path_in_dir).as_deref(), Kind::Entry);
            }
            return;
        };
        match &call.callee {
            Expression::Identifier(name) if name.name == "require" => {
                if call.arguments.len() == 1 {
                    self.add(Some(specifier), Kind::Import);
                }
            }
            Expression::Identifier(name) if name.name == "register" && self.has_module => {
                self.add(Some(specifier), Kind::Entry);
            }
            Expression::StaticMemberExpression(member) if member.property.name == "resolve" => {
                let is_resolver = match &member.object {
                    Expression::Identifier(object) => object.name == "require",
                    object => matches!(object, Expression::ImportMeta(_)),
                };
                if is_resolver {
                    self.add(Some(specifier), Kind::Entry);
                }
            }
            Expression::StaticMemberExpression(member) if member.property.name == "register" => {
                let is_module = matches!(&member.object, Expression::Identifier(object) if object.name == "module");
                if is_module && self.has_module {
                    self.add(Some(specifier), Kind::Entry);
                }
            }
            _ => {}
        }
    }
}

impl<'a> Visit<'a> for Finder {
    fn visit_import_declaration(&mut self, import: &ImportDeclaration<'a>) {
        let specifier = import.source.value.as_str();
        match specifier.map(|name| name.trim_start_matches("node:")) {
            Some("module") => self.has_module = true,
            Some("worker_threads") => self.has_worker = true,
            Some("child_process") => self.has_child_process = true,
            _ => {}
        }
        self.add(specifier, Kind::Import);
    }

    fn visit_export_from_declaration(&mut self, export: &ExportFromDeclaration<'a>) {
        self.add(export.source.value.as_str(), Kind::Import);
    }

    fn visit_export_all_declaration(&mut self, export: &ExportAllDeclaration<'a>) {
        self.add(export.source.value.as_str(), Kind::Import);
    }

    fn visit_import_expression(&mut self, import: &ImportExpression<'a>) {
        self.add(expression_text(&import.source), Kind::Import);
        walk::walk_import_expression(self, import);
    }

    fn visit_ts_import_type(&mut self, import: &TSImportType<'a>) {
        self.add(import.source.value.as_str(), Kind::Import);
        walk::walk_ts_import_type(self, import);
    }

    fn visit_ts_external_module_reference(&mut self, reference: &TSExternalModuleReference<'a>) {
        self.add(reference.expression.value.as_str(), Kind::Import);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        self.read_call(call);
        walk::walk_call_expression(self, call);
    }

    fn visit_new_expression(&mut self, new: &NewExpression<'a>) {
        if let Expression::Identifier(callee) = &new.callee {
            let first = new.arguments.first();
            // `new URL("./a.js", import.meta.url)`
            let is_url = matches!(new.arguments.get(1), Some(Argument::StaticMemberExpression(base))
                if base.property.name == "url" && matches!(base.object, Expression::ImportMeta(_)));
            if callee.name == "URL" && is_url {
                self.add(first.and_then(argument_text), Kind::Entry);
            } else if callee.name == "Worker" && self.has_worker {
                self.add(first.and_then(path_in_dir).as_deref(), Kind::Entry);
            }
        }
        walk::walk_new_expression(self, new);
    }
}

fn expression_text<'b>(expression: &'b Expression) -> Option<&'b str> {
    match expression {
        Expression::StringLiteral(text) => text.value.as_str(),
        Expression::TemplateLiteral(text) if text.expressions.is_empty() => {
            text.quasis.first()?.value.cooked.as_ref()?.as_str()
        }
        _ => None,
    }
}

fn argument_text<'b>(argument: &'b Argument) -> Option<&'b str> {
    argument.as_expression().and_then(expression_text)
}

fn method_name<'b>(callee: &'b Expression) -> Option<&'b str> {
    match callee {
        Expression::Identifier(name) => Some(name.name.as_str()),
        Expression::StaticMemberExpression(member) => Some(member.property.name.as_str()),
        _ => None,
    }
}

/// The path of `join(__dirname, "a", "b.js")`.
fn path_in_dir(argument: &Argument) -> Option<String> {
    let Argument::CallExpression(call) = argument else {
        return None;
    };
    let is_join = matches!(method_name(&call.callee), Some("join" | "resolve"));
    let (first, rest) = call.arguments.split_first()?;
    let is_dir = matches!(first, Argument::Identifier(name) if name.name == "__dirname");
    if !is_join || !is_dir || rest.is_empty() {
        return None;
    }
    let parts: Option<Vec<&str>> = rest.iter().map(argument_text).collect();
    Some(format!("./{}", parts?.join("/")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(path: &str, source: &str, kind: Kind) -> Vec<String> {
        let found = find(path, source).unwrap().found.into_iter();
        found
            .filter(|found| found.1 == kind)
            .map(|found| found.0)
            .collect()
    }

    #[test]
    fn finds_imports() {
        let source = "/// <reference path=\"./r.d.ts\" />
            import a from './a'; export * from './b'; import './c'; import d = require('./d');
            import(`./e`); require('./f'); let g: import('./g').G; /** @type {import('./h')} */
            // import('./no')
            /** @import { I } from './i' */";
        let expected = [
            "./a", "./b", "./c", "./d", "./e", "./f", "./g", "./r.d.ts", "./h", "./i",
        ];
        assert_eq!(texts("a.ts", source, Kind::Import), expected);
    }

    #[test]
    fn finds_entries() {
        let source = "import { Worker } from 'node:worker_threads';
            new URL('./a.js', import.meta.url); require.resolve('./b'); import.meta.resolve('./c');
            new Worker(path.join(__dirname, 'd', 'e.js'));";
        let expected = ["./a.js", "./b", "./c", "./d/e.js"];
        assert_eq!(texts("a.js", source, Kind::Entry), expected);
    }
}
