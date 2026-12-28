//! Parses JavaScript and TypeScript with oxc and runs the detectors on it.

use std::{collections::HashSet, sync::LazyLock};

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast_visit::{walk, Visit};
use oxc_parser::{ParseOptions, Parser};
use oxc_semantic::{Semantic, SemanticBuilder};
use oxc_span::SourceType;
use regex::Regex;

use crate::package::package_name;

/// The dialect a parser accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    /// JavaScript or Flow.
    Js,
    /// JavaScript or Flow, with JSX.
    Jsx,
    /// TypeScript, with or without JSX.
    TypeScript,
}

#[derive(Clone, Debug, Default)]
pub struct Detectors {
    pub import_declaration: bool,
    pub export_declaration: bool,
    pub require_call: bool,
    pub require_resolve_call: bool,
    pub import_equals_declaration: bool,
    pub import_call: bool,
    pub grunt_load_task_call: bool,
    pub express_view_engine: bool,
    pub import_type: bool,
    /// Finds strings that are the name of a declared package, such as
    /// `target: "pino-pretty"`. depcheck doesn't have this.
    pub literals: bool,
}

impl Detectors {
    /// The ones depcheck runs unless told otherwise.
    pub fn defaults() -> Self {
        Self {
            express_view_engine: false,
            import_type: false,
            literals: false,
            ..Self::from_names(&[
                "importDeclaration",
                "exportDeclaration",
                "requireCallExpression",
                "requireResolveCallExpression",
                "typescriptImportEqualsDeclaration",
                "importCallExpression",
                "gruntLoadTaskCallExpression",
            ])
        }
    }

    /// Like depcheck, ignores unknown names.
    pub fn from_names<S: AsRef<str>>(names: &[S]) -> Self {
        let mut detectors = Self::default();
        for name in names {
            let detector = match name.as_ref() {
                "importDeclaration" => &mut detectors.import_declaration,
                "exportDeclaration" => &mut detectors.export_declaration,
                "requireCallExpression" => &mut detectors.require_call,
                "requireResolveCallExpression" => &mut detectors.require_resolve_call,
                "typescriptImportEqualsDeclaration" => &mut detectors.import_equals_declaration,
                "importCallExpression" => &mut detectors.import_call,
                "gruntLoadTaskCallExpression" => &mut detectors.grunt_load_task_call,
                "expressViewEngine" => &mut detectors.express_view_engine,
                "typescriptImportType" => &mut detectors.import_type,
                _ => continue,
            };
            *detector = true;
        }
        detectors
    }
}

/// Code that couldn't be parsed.
#[derive(Debug)]
pub struct SyntaxError {
    pub message: String,
    /// Byte offset into the source.
    pub offset: usize,
}

/// Finds the raw specifiers used by the code, in source order.
///
/// `is_declared` tells whether a package is declared.
pub fn scan(
    source: &str,
    lang: Lang,
    detectors: &Detectors,
    is_declared: &dyn Fn(&str) -> bool,
) -> Result<Vec<String>, SyntaxError> {
    if is_deeply_nested(source) {
        return Err(SyntaxError {
            message: "The code is nested too deeply".to_string(),
            offset: 0,
        });
    }
    let run = |source_type| {
        parse(source, source_type, |program| {
            let mut scanner = Scanner {
                detectors,
                is_declared,
                found: Vec::new(),
                seen: HashSet::new(),
            };
            scanner.visit_program(program);
            scanner.found
        })
    };
    match lang {
        // Some of the syntax is only valid without JSX, such as `<a>b`. depcheck
        // always enables JSX, and rejects those files.
        Lang::TypeScript => {
            run(SourceType::tsx()).or_else(|error| run(SourceType::ts()).map_err(|_| error))
        }
        // oxc doesn't parse Flow, but most of it is valid TypeScript as well.
        Lang::Js => {
            run(SourceType::mjs()).or_else(|error| run(SourceType::ts()).map_err(|_| error))
        }
        Lang::Jsx => run(SourceType::mjs().with_jsx(true))
            .or_else(|error| run(SourceType::tsx()).map_err(|_| error)),
    }
}

/// Finds specifiers in code that can't be parsed, such as Flow or experimental
/// syntax. Missing one would report a dependency as unused, which is worse than
/// finding one in a comment.
pub fn scan_text(source: &str) -> Vec<String> {
    static SPECIFIER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?m)^\s*(?:import|export)(?-u:\b)[^'"`;()]*?(?-u:\b)from\s*['"]([^'"\n]+)['"]|^\s*import\s*['"]([^'"\n]+)['"]|(?-u:\b)(?:require|require\.resolve|import)\(\s*['"`]([^'"`$\n]+)['"`]\s*[,)]"#,
        )
        .unwrap()
    });
    let is_declared = |_: &str| false;
    let mut scanner = Scanner {
        detectors: &Detectors::default(),
        is_declared: &is_declared,
        found: Vec::new(),
        seen: HashSet::new(),
    };
    for specifier in SPECIFIER.captures_iter(source) {
        if let Some(specifier) = specifier.iter().skip(1).flatten().next() {
            scanner.add_inline_webpack(specifier.as_str());
        }
    }
    scanner.found
}

/// Parses the code and passes it to `read`.
pub fn parse<T>(
    source: &str,
    source_type: SourceType,
    read: impl FnOnce(&Program) -> T,
) -> Result<T, SyntaxError> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, source_type)
        .with_options(ParseOptions {
            preserve_parens: false,
            ..ParseOptions::default()
        })
        .parse();
    let to_error = |diagnostic: &oxc_diagnostics::OxcDiagnostic| SyntaxError {
        message: diagnostic.message.to_string(),
        offset: diagnostic
            .labels
            .first()
            .map_or(0, |label| label.offset() as usize),
    };
    if let Some(diagnostic) = parsed.diagnostics.first() {
        return Err(to_error(diagnostic));
    }
    // Early errors such as redeclarations.
    let semantic = SemanticBuilder::new()
        .with_check_syntax_error(true)
        .with_build_nodes(false)
        .build(&parsed.program);
    if let Some(diagnostic) = semantic.diagnostics.first() {
        return Err(to_error(diagnostic));
    }
    Ok(read(&parsed.program))
}

/// Parses with what is needed to follow names. Only code that can't be parsed
/// at all is an error.
pub fn parse_with_nodes<T>(
    source: &str,
    source_type: SourceType,
    read: impl FnOnce(&Semantic) -> T,
) -> Option<T> {
    if is_deeply_nested(source) {
        return None;
    }
    let allocator = Allocator::default();
    let options = ParseOptions {
        preserve_parens: false,
        ..ParseOptions::default()
    };
    let parser = Parser::new(&allocator, source, source_type).with_options(options);
    let parsed = parser.parse();
    if !parsed.diagnostics.is_empty() {
        return None;
    }
    let built = SemanticBuilder::new()
        .with_build_nodes(true)
        .build(&parsed.program);
    Some(read(&built.semantic))
}

/// Recursing into very deep code would overflow the stack, which aborts the
/// process.
///
/// This counts brackets, strings and comments included, so it's only an
/// estimate. Nesting without brackets, as in `a = a = a`, takes less stack and
/// is left to the size of the stack.
fn is_deeply_nested(source: &str) -> bool {
    const MAX_DEPTH: usize = 10_000;
    let mut depth = 0_usize;
    source.bytes().any(|byte| {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        depth > MAX_DEPTH
    })
}

struct Scanner<'o> {
    detectors: &'o Detectors,
    is_declared: &'o dyn Fn(&str) -> bool,
    found: Vec<String>,
    seen: HashSet<String>,
}

impl Scanner<'_> {
    fn add(&mut self, specifier: &str) {
        if !self.seen.contains(specifier) {
            self.seen.insert(specifier.to_string());
            self.found.push(specifier.to_string());
        }
    }

    /// Adds a specifier that may use webpack's inline loader syntax.
    fn add_inline_webpack(&mut self, value: &str) {
        let parts: Vec<&str> = value.split('!').collect();
        if parts.len() == 1 {
            if !is_url(value) {
                self.add(value);
            }
        } else if let ("", Some((loader, _))) = (parts[0], parts[1].split_once('?')) {
            self.add(loader);
        } else {
            for part in parts {
                self.add(part);
            }
        }
    }

    /// Handles `jest.mock("a")`, `vi.importActual("a")` and the like.
    fn detect_mock(&mut self, call: &CallExpression) {
        let Expression::StaticMemberExpression(callee) = &call.callee else {
            return;
        };
        let is_runner = matches!(&callee.object, Expression::Identifier(object)
            if matches!(object.name.as_str(), "jest" | "vi" | "vitest" | "mock"));
        if let (true, Some(Argument::StringLiteral(name))) = (is_runner, call.arguments.first()) {
            let name = name.value.as_str().and_then(package_name);
            if let Some(name) = name.filter(|name| (self.is_declared)(name)) {
                self.add(&name);
            }
        }
    }

    fn detect_call<'a>(&mut self, call: &CallExpression<'a>) {
        // Babel makes calls in an optional chain OptionalCallExpressions, which
        // no detector matches.
        if call.optional {
            return;
        }
        let argument = call.arguments.first();

        if let Expression::Identifier(callee) = &call.callee {
            if self.detectors.require_call && callee.name == "require" && call.arguments.len() == 1
            {
                let value = match argument {
                    Some(Argument::StringLiteral(literal)) => text(literal),
                    Some(Argument::TemplateLiteral(template)) => raw_template(template),
                    _ => None,
                };
                if let Some(value) = value {
                    self.add_inline_webpack(value);
                }
            }
            return;
        }

        let Some(member) = call.callee.as_member_expression() else {
            return;
        };
        let object = match member.object() {
            Expression::Identifier(object) => object.name.as_str(),
            _ => "",
        };
        // Like the detectors, take `a[b]` for `a.b`.
        let property = match member {
            MemberExpression::StaticMemberExpression(member) => member.property.name.as_str(),
            MemberExpression::ComputedMemberExpression(member) => match &member.expression {
                Expression::Identifier(property) => property.name.as_str(),
                _ => return,
            },
            MemberExpression::PrivateFieldExpression(_) => return,
        };
        // Check the name first: walking the chain for every call in it would
        // take quadratic time.
        if !matches!(
            property,
            "resolve" | "import" | "loadNpmTasks" | "set" | "setViewEngine"
        ) || in_optional_chain(&call.callee)
        {
            return;
        }
        let string = |argument: Option<&Argument<'a>>| match argument {
            Some(Argument::StringLiteral(literal)) => text(literal),
            _ => None,
        };
        let detectors = self.detectors;
        let value =
            if detectors.require_resolve_call && object == "require" && property == "resolve" {
                string(argument)
            } else if detectors.import_call && object == "System" && property == "import" {
                match argument {
                    Some(Argument::TemplateLiteral(template)) => raw_template(template),
                    _ => string(argument),
                }
            } else if detectors.grunt_load_task_call && property == "loadNpmTasks" {
                string(argument)
            } else if detectors.express_view_engine
                && property == "set"
                && string(argument) == Some("view engine")
            {
                string(call.arguments.get(1))
            } else if detectors.express_view_engine && property == "setViewEngine" {
                // The same in NestJS
                string(argument)
            } else {
                None
            };
        if let Some(value) = value {
            self.add(value);
        }
    }
}

/// The text of a string literal, unless it isn't valid Unicode.
fn text<'a>(literal: &StringLiteral<'a>) -> Option<&'a str> {
    literal.value.as_str()
}

/// The text of a template literal without substitutions, not unescaped.
fn raw_template<'a>(template: &TemplateLiteral<'a>) -> Option<&'a str> {
    match template.quasis.as_slice() {
        [quasi] => Some(quasi.value.raw.as_str()),
        _ => None,
    }
}

impl<'a> Visit<'a> for Scanner<'_> {
    fn visit_import_declaration(&mut self, import: &ImportDeclaration<'a>) {
        if !self.detectors.import_declaration {
            return;
        }
        let Some(source) = text(&import.source).filter(|source| !source.is_empty()) else {
            return;
        };
        if import.import_kind == ImportOrExportKind::Type {
            // `import type` only needs the types, if they are declared.
            let package = source.split('/').next().unwrap_or_default();
            let types_package = format!("@types/{package}");
            if (self.is_declared)(&types_package) {
                self.add(&types_package);
                return;
            }
        }
        self.add_inline_webpack(source);
    }

    fn visit_export_from_declaration(&mut self, export: &ExportFromDeclaration<'a>) {
        self.add_export(&export.source);
    }

    fn visit_export_all_declaration(&mut self, export: &ExportAllDeclaration<'a>) {
        self.add_export(&export.source);
    }

    fn visit_ts_import_equals_declaration(&mut self, import: &TSImportEqualsDeclaration<'a>) {
        if let TSModuleReference::ExternalModuleReference(reference) = &import.module_reference {
            if self.detectors.import_equals_declaration {
                if let Some(value) = text(&reference.expression) {
                    self.add_inline_webpack(value);
                }
            }
        }
    }

    fn visit_import_expression(&mut self, import: &ImportExpression<'a>) {
        walk::walk_import_expression(self, import);
        if !self.detectors.import_call {
            return;
        }
        let value = match &import.source {
            Expression::StringLiteral(literal) => text(literal),
            Expression::TemplateLiteral(template) => raw_template(template),
            _ => None,
        };
        if let Some(value) = value {
            self.add(value);
        }
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        // Children first, the order upstream lists nodes in.
        walk::walk_call_expression(self, call);
        self.detect_call(call);
        if self.detectors.literals {
            self.detect_mock(call);
        }
    }

    fn visit_string_literal(&mut self, literal: &StringLiteral<'a>) {
        // Other names may be ordinary words.
        let is_distinctive = |name: &str| name.contains(['-', '/', '.']);
        if self.detectors.literals {
            let name = literal.value.as_str().filter(|text| text.len() < 100);
            let name = name
                .filter(|text| is_distinctive(text))
                .and_then(package_name);
            if let Some(name) = name.filter(|name| is_distinctive(name) && (self.is_declared)(name))
            {
                self.add(&name);
            }
        }
    }

    fn visit_switch_case(&mut self, case: &SwitchCase<'a>) {
        // The test comes last, like in Babel's AST.
        self.visit_statements(&case.consequent);
        if let Some(test) = &case.test {
            self.visit_expression(test);
        }
    }

    fn visit_ts_import_type(&mut self, import: &TSImportType<'a>) {
        walk::walk_ts_import_type(self, import);
        if self.detectors.import_type {
            if let Some(value) = text(&import.source) {
                self.add(value);
            }
        }
    }
}

impl Scanner<'_> {
    fn add_export(&mut self, source: &StringLiteral) {
        if !self.detectors.export_declaration {
            return;
        }
        if let Some(source) = text(source).filter(|source| !source.is_empty()) {
            self.add(source);
        }
    }
}

/// Whether the expression is part of a chain after its first `?.`.
fn in_optional_chain(mut expression: &Expression) -> bool {
    loop {
        expression = match expression {
            Expression::CallExpression(call) => {
                if call.optional {
                    return true;
                }
                &call.callee
            }
            Expression::TSNonNullExpression(non_null) => &non_null.expression,
            _ => match expression.as_member_expression() {
                Some(member) => {
                    if member.optional() {
                        return true;
                    }
                    member.object()
                }
                None => return false,
            },
        };
    }
}

fn is_url(value: &str) -> bool {
    ["http://", "https://"].iter().any(|scheme| {
        value
            .get(..scheme.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(scheme))
    })
}
