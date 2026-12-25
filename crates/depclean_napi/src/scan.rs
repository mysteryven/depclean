//! Parses a file with oxc and runs depcheck's default detectors on it.
//!
//! The contract is to report exactly what the Babel path would, or `None`.
//! `None` sends the file to Babel, which then decides whether it is invalid and
//! with which error. Anything Babel may treat differently has to bail out.

use std::{collections::HashSet, fs, path::Path};

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast_visit::{walk, Visit};
use oxc_parser::{ParseOptions, Parser};
use oxc_semantic::SemanticBuilder;
use oxc_span::{SourceType, Span};

use crate::vue;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Jsx,
    TypeScript,
    Vue,
}

#[derive(Default)]
pub struct Detectors {
    import_declaration: bool,
    export_declaration: bool,
    require_call: bool,
    require_resolve_call: bool,
    import_equals_declaration: bool,
    import_call: bool,
    grunt_load_task_call: bool,
}

impl Detectors {
    /// Fails with the first name that isn't a known detector.
    pub fn from_names(names: &[String]) -> Result<Self, &str> {
        let mut detectors = Self::default();
        for name in names {
            let detector = match name.as_str() {
                "importDeclaration" => &mut detectors.import_declaration,
                "exportDeclaration" => &mut detectors.export_declaration,
                "requireCallExpression" => &mut detectors.require_call,
                "requireResolveCallExpression" => &mut detectors.require_resolve_call,
                "typescriptImportEqualsDeclaration" => &mut detectors.import_equals_declaration,
                "importCallExpression" => &mut detectors.import_call,
                "gruntLoadTaskCallExpression" => &mut detectors.grunt_load_task_call,
                unknown => return Err(unknown),
            };
            *detector = true;
        }
        Ok(detectors)
    }
}

pub struct ScanOptions {
    /// Declared `@types/*` packages.
    types_packages: HashSet<String>,
    detectors: Detectors,
}

impl ScanOptions {
    pub fn new(deps: Vec<String>, detectors: Detectors) -> Self {
        let types_packages = deps
            .into_iter()
            .filter(|dep| dep.starts_with("@types/"))
            .collect();
        Self {
            types_packages,
            detectors,
        }
    }
}

pub fn scan_file(path: &Path, lang: Lang, options: &ScanOptions) -> Option<Vec<String>> {
    let source = fs::read(path).ok()?;
    let source = String::from_utf8_lossy(&source);
    if lang == Lang::Vue {
        // Upstream parses every script as TypeScript, whatever its `lang`.
        let script = vue::extract_scripts(&source)?;
        return scan_source(&script, Lang::TypeScript, options);
    }
    scan_source(&source, lang, options)
}

fn scan_source(source: &str, lang: Lang, options: &ScanOptions) -> Option<Vec<String>> {
    let differs = match lang {
        Lang::Jsx => has_flow_comment(source),
        Lang::TypeScript | Lang::Vue => has_html_comment(source),
    };
    if differs || is_deeply_nested(source) {
        return None;
    }

    // Upstream enables JSX for every TypeScript file, `.ts` included.
    let source_type = match lang {
        Lang::Jsx => SourceType::mjs().with_jsx(true),
        Lang::TypeScript | Lang::Vue => SourceType::tsx(),
    };
    let allocator = Allocator::default();
    let mut parsed = Parser::new(&allocator, source, source_type)
        .with_options(ParseOptions {
            preserve_parens: false,
            ..ParseOptions::default()
        })
        .parse();
    if parsed.fatal_error || parsed.is_flow_language || !parsed.diagnostics.is_empty() {
        return None;
    }

    // Early errors such as redeclarations, which Babel reports while parsing.
    // Check TypeScript by the rules for JavaScript: oxc leaves many of its
    // errors to tsc, and a false alarm only costs a second parse.
    parsed.program.source_type = SourceType::mjs().with_jsx(true);
    let semantic = SemanticBuilder::new()
        .with_check_syntax_error(true)
        .with_build_nodes(false)
        .build(&parsed.program);
    if !semantic.diagnostics.is_empty() {
        return None;
    }

    let mut scanner = Scanner {
        options,
        lang,
        found: Vec::new(),
        seen: HashSet::new(),
        bail: false,
    };
    scanner.visit_program(&parsed.program);
    (!scanner.bail).then_some(scanner.found)
}

/// Recursing into very deep code would overflow the stack, which aborts the
/// process. Babel throws an error instead.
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

/// Babel's `typescript` plugin rejects HTML-like comments.
fn has_html_comment(source: &str) -> bool {
    source.contains("<!--")
        || source
            .lines()
            .any(|line| line.trim_start().starts_with("-->"))
}

/// Babel's `flowComments` plugin parses the code inside `/*:: */`, `/*: */`
/// and `/*flow-include */`.
fn has_flow_comment(source: &str) -> bool {
    source.match_indices("/*").any(|(index, _)| {
        let comment = source[index + 2..].trim_start_matches([' ', '\t']);
        comment.starts_with(':') || comment.starts_with("flow-include")
    })
}

struct Scanner<'o> {
    options: &'o ScanOptions,
    lang: Lang,
    found: Vec<String>,
    seen: HashSet<String>,
    bail: bool,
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

    /// The text of a string literal. Bails out if it isn't valid UTF-8.
    fn text<'a>(&mut self, literal: &StringLiteral<'a>) -> Option<&'a str> {
        let text = literal.value.as_str();
        self.bail |= text.is_none();
        text
    }

    /// The text of a template literal without substitutions, not unescaped.
    fn raw_template<'a>(&mut self, template: &TemplateLiteral<'a>) -> Option<&'a str> {
        let [quasi] = template.quasis.as_slice() else {
            return None;
        };
        let raw = quasi.value.raw.as_str();
        // Babel normalizes line endings.
        self.bail |= raw.contains('\r');
        Some(raw)
    }

    fn check_with_clause(&mut self, clause: Option<&WithClause>) {
        // Only the TypeScript parser accepts the legacy `assert` keyword.
        if self.lang == Lang::Jsx
            && clause.is_some_and(|clause| clause.keyword == WithClauseKeyword::Assert)
        {
            self.bail = true;
        }
    }

    fn detect_call(&mut self, call: &CallExpression) {
        // Babel makes calls in an optional chain OptionalCallExpressions, which
        // no detector matches.
        if call.optional {
            return;
        }
        let argument = call.arguments.first();

        if let Expression::Identifier(callee) = &call.callee {
            if self.options.detectors.require_call
                && callee.name == "require"
                && call.arguments.len() == 1
            {
                let value = match argument {
                    Some(Argument::StringLiteral(literal)) => self.text(literal),
                    Some(Argument::TemplateLiteral(template)) => self.raw_template(template),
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
        if !matches!(property, "resolve" | "import" | "loadNpmTasks")
            || in_optional_chain(&call.callee)
        {
            return;
        }
        let detectors = &self.options.detectors;
        if detectors.require_resolve_call && object == "require" && property == "resolve" {
            match argument {
                Some(Argument::StringLiteral(literal)) => {
                    if let Some(value) = self.text(literal) {
                        self.add(value);
                    }
                }
                // Babel stores its value as a string.
                Some(Argument::BigIntLiteral(_)) => self.bail = true,
                _ => {}
            }
        } else if detectors.import_call && object == "System" && property == "import" {
            match argument {
                Some(Argument::StringLiteral(literal)) => {
                    if let Some(value) = self.text(literal) {
                        self.add(value);
                    }
                }
                Some(Argument::TemplateLiteral(template)) => {
                    if let Some(value) = self.raw_template(template) {
                        self.add(value);
                    }
                }
                Some(Argument::BigIntLiteral(_)) => self.bail = true,
                _ => {}
            }
        } else if detectors.grunt_load_task_call && property == "loadNpmTasks" {
            match argument {
                Some(Argument::StringLiteral(literal)) => {
                    if let Some(value) = self.text(literal) {
                        self.add(value);
                    }
                }
                None => {}
                // Upstream fails the whole file on a value that isn't a string.
                Some(_) => self.bail = true,
            }
        }
    }
}

impl<'a> Visit<'a> for Scanner<'_> {
    fn visit_import_declaration(&mut self, import: &ImportDeclaration<'a>) {
        self.check_with_clause(import.with_clause.as_deref());
        // `import defer` and `import source` need plugins upstream doesn't enable.
        self.bail |= import.phase.is_some();
        if !self.options.detectors.import_declaration {
            return;
        }
        let Some(source) = self
            .text(&import.source)
            .filter(|source| !source.is_empty())
        else {
            return;
        };
        if import.import_kind == ImportOrExportKind::Type {
            // `import type` only needs the types, if they are declared.
            let package = source.split('/').next().unwrap_or_default();
            let types_package = format!("@types/{package}");
            if self.options.types_packages.contains(&types_package) {
                self.add(&types_package);
                return;
            }
        }
        self.add_inline_webpack(source);
    }

    fn visit_export_from_declaration(&mut self, export: &ExportFromDeclaration<'a>) {
        self.check_with_clause(export.with_clause.as_deref());
        self.add_export(&export.source);
    }

    fn visit_export_all_declaration(&mut self, export: &ExportAllDeclaration<'a>) {
        self.check_with_clause(export.with_clause.as_deref());
        self.add_export(&export.source);
    }

    fn visit_ts_import_equals_declaration(&mut self, import: &TSImportEqualsDeclaration<'a>) {
        if let TSModuleReference::ExternalModuleReference(reference) = &import.module_reference {
            if self.options.detectors.import_equals_declaration {
                if let Some(value) = self.text(&reference.expression) {
                    self.add_inline_webpack(value);
                }
            }
        }
    }

    fn visit_import_expression(&mut self, import: &ImportExpression<'a>) {
        walk::walk_import_expression(self, import);
        self.bail |= import.phase.is_some();
        if !self.options.detectors.import_call {
            return;
        }
        let value = match &import.source {
            Expression::StringLiteral(literal) => self.text(literal),
            Expression::TemplateLiteral(template) => self.raw_template(template),
            Expression::BigIntLiteral(_) => {
                self.bail = true;
                None
            }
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
    }

    fn visit_switch_case(&mut self, case: &SwitchCase<'a>) {
        // Babel lists the test last.
        self.visit_statements(&case.consequent);
        if let Some(test) = &case.test {
            self.visit_expression(test);
        }
    }

    fn visit_export_declaration(&mut self, export: &ExportDeclaration<'a>) {
        if let Declaration::ClassDeclaration(class) = &export.declaration {
            self.check_decorators(export.span, class);
        }
        walk::walk_export_declaration(self, export);
    }

    fn visit_export_default_declaration(&mut self, export: &ExportDefaultDeclaration<'a>) {
        if let ExportDefaultDeclarationKind::ClassDeclaration(class) = &export.declaration {
            self.check_decorators(export.span, class);
        }
        walk::walk_export_default_declaration(self, export);
    }

    fn visit_accessor_property(&mut self, _: &AccessorProperty<'a>) {
        // `accessor x` needs a plugin upstream doesn't enable.
        self.bail = true;
    }

    fn visit_variable_declaration(&mut self, declaration: &VariableDeclaration<'a>) {
        // Only the TypeScript parser enables `using`.
        if self.lang == Lang::Jsx && declaration.kind.is_using() {
            self.bail = true;
        }
        walk::walk_variable_declaration(self, declaration);
    }
}

impl Scanner<'_> {
    /// Upstream only accepts decorators before `export`, not after it.
    fn check_decorators(&mut self, export: Span, class: &Class) {
        self.bail |= class
            .decorators
            .iter()
            .any(|decorator| decorator.span.start > export.start);
    }

    fn add_export(&mut self, source: &StringLiteral) {
        if !self.options.detectors.export_declaration {
            return;
        }
        if let Some(source) = self.text(source).filter(|source| !source.is_empty()) {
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
