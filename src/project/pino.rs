//! Finds the transports that a call of pino names.

use oxc_ast::{ast::*, AstKind};
use oxc_semantic::Semantic;
use oxc_span::GetSpan;

use super::imports::argument_text;

/// Gives each target in `pino({ transport: { target: "a" } })` with its offset.
/// See https://getpino.io/#/docs/transports.
pub fn find<'a>(semantic: &Semantic<'a>) -> Vec<(&'a str, u32)> {
    let mut found = Vec::new();
    if !semantic.source_text().contains("pino") {
        return found;
    }
    for node in semantic.nodes().iter() {
        let AstKind::CallExpression(call) = node.kind() else {
            continue;
        };
        let Some(Argument::ObjectExpression(options)) = call.arguments.first() else {
            continue;
        };
        match &call.callee {
            Expression::Identifier(name) => match imported(semantic, name) {
                Some("transport") => find_targets(options, &mut found),
                Some("default" | "pino") => {
                    for (_, value) in properties(options, &["transport"]) {
                        find_in_value(value, &mut found);
                    }
                }
                _ => {}
            },
            Expression::StaticMemberExpression(member) if member.property.name == "transport" => {
                if let Expression::Identifier(name) = &member.object {
                    if matches!(imported(semantic, name), Some("default" | "pino")) {
                        find_targets(options, &mut found);
                    }
                }
            }
            _ => {}
        }
    }
    found
}

/// The export of pino that a name stands for.
fn imported<'a>(semantic: &Semantic<'a>, name: &IdentifierReference) -> Option<&'a str> {
    let scoping = semantic.scoping();
    let symbol = scoping.get_reference(name.reference_id()).symbol_id()?;
    let id = scoping.symbol_declaration(symbol);
    let nodes = semantic.nodes();
    let name = match nodes.kind(id) {
        AstKind::ImportDefaultSpecifier(_) | AstKind::ImportNamespaceSpecifier(_) => "default",
        AstKind::ImportSpecifier(specifier) => match &specifier.imported {
            ModuleExportName::IdentifierName(name) => name.name.as_str(),
            _ => return None,
        },
        AstKind::VariableDeclarator(declarator) => {
            let Some(Expression::CallExpression(call)) = &declarator.init else {
                return None;
            };
            let source = call.arguments.first().and_then(argument_text);
            let is_pino = call.callee.is_specific_id("require") && source == Some("pino");
            let is_whole = declarator.id.get_identifier_name().is_some();
            return (is_pino && is_whole).then_some("default");
        }
        _ => return None,
    };
    let AstKind::ImportDeclaration(import) = nodes.parent_kind(id) else {
        return None;
    };
    (import.source.value == "pino").then_some(name)
}

fn properties<'o, 'a>(
    object: &'o ObjectExpression<'a>,
    wanted: &'o [&str],
) -> impl Iterator<Item = (&'o str, &'o Expression<'a>)> {
    object.properties.iter().filter_map(|property| {
        let ObjectPropertyKind::ObjectProperty(property) = property else {
            return None;
        };
        let name = property.key.static_name()?;
        let name = wanted.iter().find(|wanted| name == **wanted)?;
        Some((*name, &property.value))
    })
}

fn find_targets<'a>(options: &ObjectExpression<'a>, found: &mut Vec<(&'a str, u32)>) {
    for (name, value) in properties(options, &["target", "targets", "pipeline"]) {
        match name {
            "target" => {
                let target = literal(value);
                found.extend(target.map(|target| (target, value.span().start)));
            }
            _ => find_in_value(value, found),
        }
    }
}

fn literal<'a>(value: &Expression<'a>) -> Option<&'a str> {
    match value {
        Expression::StringLiteral(text) => text.value.as_str(),
        _ => None,
    }
}

fn find_in_value<'a>(value: &Expression<'a>, found: &mut Vec<(&'a str, u32)>) {
    match value {
        Expression::ObjectExpression(options) => find_targets(options, found),
        Expression::ArrayExpression(items) => {
            for item in items
                .elements
                .iter()
                .filter_map(|item| item.as_expression())
            {
                find_in_value(item, found);
            }
        }
        Expression::ConditionalExpression(choice) => {
            find_in_value(&choice.consequent, found);
            find_in_value(&choice.alternate, found);
        }
        _ => {}
    }
}
