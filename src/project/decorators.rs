//! Finds what the classes of web components register, and the files that their
//! decorators name.

use oxc_ast::{ast::*, AstKind};
use oxc_semantic::{NodeId, Semantic};
use oxc_span::GetSpan;

use super::{imports::origin_of, tools::ast::property_values};

const FAST: &str = "@microsoft/fast-element";

/// Whether a decorator adds the class to the elements of a page.
fn registers((module, name): (&str, &str)) -> bool {
    match name {
        // See https://lit.dev/docs/components/defining/ and https://fast.design.
        "customElement" => {
            let is_in = |name: &str| {
                let rest = module.strip_prefix(name);
                rest.is_some_and(|rest| matches!(rest, "" | ".js") || rest.starts_with('/'))
            };
            let modules = [
                "lit/decorators",
                "lit-element/decorators",
                "@lit/reactive-element/decorators",
            ];
            matches!(module, "lit-element" | FAST) || modules.into_iter().any(is_in)
        }
        // See https://catalyst.rocks/guide/your-first-component.
        "controller" => module == "@github/catalyst",
        // See https://stenciljs.com/docs/component.
        "Component" => module == "@stencil/core",
        _ => false,
    }
}

/// The local names of classes that something at runtime knows, and `default` for
/// one without a name.
pub fn find_registered(semantic: &Semantic) -> Vec<String> {
    let mut found = Vec::new();
    for node in semantic.nodes().iter() {
        let name = match node.kind() {
            AstKind::Class(class) => {
                let mut decorators = class.decorators.iter();
                let is_registered = decorators.any(|decorator| {
                    let callee = match &decorator.expression {
                        Expression::CallExpression(call) => &call.callee,
                        expression => expression,
                    };
                    origin_of(semantic, callee).is_some_and(registers)
                });
                is_registered.then(|| exported_name(semantic, node.id(), class))
            }
            AstKind::CallExpression(call) => Some(defined(semantic, call)),
            _ => None,
        };
        found.extend(name.flatten());
    }
    found
}

/// The name that an export of the class can have. Classes in functions have none.
fn exported_name(semantic: &Semantic, id: NodeId, class: &Class) -> Option<String> {
    let Some(name) = &class.id else {
        let parent = semantic.nodes().parent_kind(id);
        let is_default = matches!(parent, AstKind::ExportDefaultDeclaration(_));
        return is_default.then(|| "default".to_string());
    };
    let root = semantic.scoping().get_root_binding(name.name);
    (root == Some(name.symbol_id())).then(|| name.name.to_string())
}

/// The class in `Class.define("name")`, if it's an element of FAST.
fn defined(semantic: &Semantic, call: &CallExpression) -> Option<String> {
    let Expression::StaticMemberExpression(callee) = &call.callee else {
        return None;
    };
    let Expression::Identifier(name) = &callee.object else {
        return None;
    };
    if !matches!(callee.property.name.as_str(), "define" | "defineAsync") {
        return None;
    }
    let scoping = semantic.scoping();
    let symbol = scoping.get_reference(name.reference_id()).symbol_id()?;
    let id = scoping.symbol_declaration(symbol);
    let AstKind::Class(class) = semantic.nodes().kind(id) else {
        return None;
    };
    let is_base = |value: &Expression| origin_of(semantic, value) == Some((FAST, "FASTElement"));
    let is_element = match &class.heritage.as_ref()?.expression {
        // A mixin
        Expression::CallExpression(call) => {
            let mut arguments = call.arguments.iter().filter_map(Argument::as_expression);
            arguments.any(is_base)
        }
        base => is_base(base),
    };
    is_element
        .then(|| exported_name(semantic, id, class))
        .flatten()
}

/// The stylesheets in `@Component({ styleUrl: "a.css" })` of Angular and Stencil.
pub fn find_styles(semantic: &Semantic) -> Vec<(String, u32)> {
    let mut found = Vec::new();
    for node in semantic.nodes().iter() {
        let AstKind::Decorator(decorator) = node.kind() else {
            continue;
        };
        let Expression::CallExpression(call) = &decorator.expression else {
            continue;
        };
        let known = ["@angular/core", "@stencil/core"].map(|module| (module, "Component"));
        let is_component = origin_of(semantic, &call.callee);
        if !is_component.is_some_and(|origin| known.contains(&origin)) {
            continue;
        }
        let Some(Argument::ObjectExpression(options)) = call.arguments.first() else {
            continue;
        };
        for key in ["styleUrl", "styleUrls"] {
            let paths = property_values(options, key).into_iter();
            found.extend(paths.map(|path| {
                let path = match path.starts_with(['.', '/']) {
                    true => path,
                    false => format!("./{path}"),
                };
                (path, options.span().start)
            }));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use oxc_span::SourceType;

    use super::*;
    use crate::scan::parse_with_nodes;

    #[test]
    fn finds_styles_of_components() {
        let source =
            "import { Component as A } from '@angular/core'; import { Component } from 'b';
            @A({ styleUrl: 'a.css', styleUrls: ['../b.css', c], template: '' }) class D {}
            @Component({ styleUrl: 'e.css' }) class E {}";
        let found = parse_with_nodes(source, SourceType::ts(), find_styles);
        let found: Vec<String> = found.unwrap().into_iter().map(|(path, _)| path).collect();
        assert_eq!(found, ["./a.css", "../b.css"]);
    }
}
