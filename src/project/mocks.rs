//! Finds the modules that calls such as `jest.mock("a")` name.

use std::collections::HashSet;

use oxc_ast::{ast::*, AstKind};
use oxc_semantic::Semantic;
use oxc_span::GetSpan;

use super::imports::argument_text;

/// A module that a test loads or replaces.
pub struct Mock {
    pub specifier: String,
    pub offset: u32,
    /// The test gets the module itself.
    pub is_loaded: bool,
}

/// See https://jestjs.io/docs/jest-object#mock-modules.
pub fn find(semantic: &Semantic) -> Vec<Mock> {
    let mut loaded = Vec::new();
    let mut replaced = Vec::new();
    // These don't have to exist. ES modules have mocks of their own.
    let mut made_up = HashSet::new();
    if !semantic.source_text().contains("jest") {
        return loaded;
    }
    for node in semantic.nodes().iter() {
        let AstKind::CallExpression(call) = node.kind() else {
            continue;
        };
        let Some((method, specifier, offset)) = read_call(semantic, call) else {
            continue;
        };
        let is_module = matches!(method, "unstable_mockModule" | "unstable_unmockModule");
        let is_loaded = method == "requireActual";
        let mock = Mock {
            specifier: specifier.to_string(),
            offset,
            is_loaded,
        };
        match method {
            "requireActual" | "createMockFromModule" => loaded.push(mock),
            "mock" | "doMock" | "unstable_mockModule" if is_made_up(call) => {
                made_up.insert((mock.specifier, is_module));
            }
            "mock"
            | "doMock"
            | "requireMock"
            | "unmock"
            | "dontMock"
            | "deepUnmock"
            | "setMock"
            | "unstable_mockModule"
            | "unstable_unmockModule" => replaced.push((mock, is_module)),
            _ => {}
        }
    }
    let replaced = replaced.into_iter().filter(|(mock, is_module)| {
        let key = (mock.specifier.clone(), *is_module);
        !made_up.contains(&key)
    });
    loaded.extend(replaced.map(|(mock, _)| mock));
    loaded
}

/// The method and the module in `jest.method("module")`.
fn read_call<'c>(semantic: &Semantic, call: &'c CallExpression) -> Option<(&'c str, &'c str, u32)> {
    let Expression::StaticMemberExpression(member) = &call.callee else {
        return None;
    };
    let Expression::Identifier(object) = &member.object else {
        return None;
    };
    let first = call.arguments.first()?;
    let specifier = argument_text(first)?;
    let method = member.property.name.as_str();
    is_jest(semantic, object).then_some((method, specifier, first.span().start))
}

/// It's a global, unless a file imports it.
fn is_jest(semantic: &Semantic, name: &IdentifierReference) -> bool {
    let reference = semantic.scoping().get_reference(name.reference_id());
    match reference.symbol_id() {
        Some(_) => is_imported(semantic, name, &[("@jest/globals", "jest")]),
        None => name.name == "jest",
    }
}

/// Whether a name is an import of one of these, given as module and name.
pub fn is_imported(
    semantic: &Semantic,
    name: &IdentifierReference,
    wanted: &[(&str, &str)],
) -> bool {
    let scoping = semantic.scoping();
    let symbol = scoping.get_reference(name.reference_id()).symbol_id();
    let Some(id) = symbol.map(|symbol| scoping.symbol_declaration(symbol)) else {
        return false;
    };
    let nodes = semantic.nodes();
    let AstKind::ImportSpecifier(specifier) = nodes.kind(id) else {
        return false;
    };
    let AstKind::ImportDeclaration(import) = nodes.parent_kind(id) else {
        return false;
    };
    let module = import.source.value.as_str();
    let imported = specifier.imported.name();
    let mut wanted = wanted.iter();
    wanted.any(|(from, name)| module == Some(*from) && imported.as_str() == *name)
}

/// Whether the options have `virtual: true`.
fn is_made_up(call: &CallExpression) -> bool {
    let Some(Argument::ObjectExpression(options)) = call.arguments.get(2) else {
        return false;
    };
    options.properties.iter().any(|property| match property {
        ObjectPropertyKind::ObjectProperty(property) => {
            property
                .key
                .static_name()
                .is_some_and(|name| name == "virtual")
                && matches!(&property.value, Expression::BooleanLiteral(value) if value.value)
        }
        ObjectPropertyKind::SpreadProperty(_) => false,
    })
}
