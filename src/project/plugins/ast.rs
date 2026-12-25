//! Reads the code of configuration files, for what their value doesn't show.

use oxc_ast::ast::*;
use oxc_ast_visit::{walk, Visit};

pub fn string_value<'e>(expression: &'e Expression) -> Option<&'e str> {
    match expression {
        Expression::StringLiteral(literal) => literal.value.as_str(),
        Expression::TemplateLiteral(template) => match template.quasis.as_slice() {
            [quasi] => quasi.value.cooked.as_ref()?.as_str(),
            _ => None,
        },
        _ => None,
    }
}

pub fn key_of(property: &ObjectProperty) -> Option<String> {
    Some(property.key.static_name()?.as_str()?.to_string())
}

/// The properties of an object, without what it spreads.
pub fn properties<'e, 'a>(
    object: &'e ObjectExpression<'a>,
) -> impl Iterator<Item = &'e ObjectProperty<'a>> {
    object
        .properties
        .iter()
        .filter_map(|property| match property {
            ObjectPropertyKind::ObjectProperty(property) => Some(&**property),
            ObjectPropertyKind::SpreadProperty(_) => None,
        })
}

pub fn find_property<'e, 'a>(
    object: &'e ObjectExpression<'a>,
    name: &str,
) -> Option<&'e Expression<'a>> {
    let mut properties = properties(object);
    let property = properties.find(|property| key_of(property).as_deref() == Some(name))?;
    Some(&property.value)
}

pub fn find_object<'e, 'a>(
    object: &'e ObjectExpression<'a>,
    name: &str,
) -> Option<&'e ObjectExpression<'a>> {
    match find_property(object, name)? {
        Expression::ObjectExpression(object) => Some(object),
        _ => None,
    }
}

/// The strings that a property has: one, those of a list, or those of an object.
pub fn property_values(object: &ObjectExpression, name: &str) -> Vec<String> {
    let named = properties(object).filter(|property| key_of(property).as_deref() == Some(name));
    let values = named.flat_map(|property| match &property.value {
        Expression::ArrayExpression(array) => {
            let items = array.elements.iter();
            let items = items.filter_map(ArrayExpressionElement::as_expression);
            items.filter_map(string_value).collect()
        }
        Expression::ObjectExpression(object) => {
            let values = properties(object).map(|property| &property.value);
            values.filter_map(string_value).collect()
        }
        value => string_value(value).into_iter().collect::<Vec<_>>(),
    });
    values.map(String::from).collect()
}

/// The strings that properties with this name have, in any object of the code.
pub fn collect_values(program: &Program, name: &str) -> Vec<String> {
    struct Collector<'n> {
        name: &'n str,
        values: Vec<String>,
    }
    impl<'a> Visit<'a> for Collector<'_> {
        fn visit_object_expression(&mut self, object: &ObjectExpression<'a>) {
            for value in property_values(object, self.name) {
                if !self.values.contains(&value) {
                    self.values.push(value);
                }
            }
            walk::walk_object_expression(self, object);
        }
    }
    let mut collector = Collector {
        name,
        values: Vec::new(),
    };
    collector.visit_program(program);
    collector.values
}

/// The strings in a list, and those that start a list in it.
pub fn string_values<'e>(expression: Option<&'e Expression>) -> Vec<&'e str> {
    let Some(Expression::ArrayExpression(array)) = expression else {
        return Vec::new();
    };
    let items = array.elements.iter().filter_map(|item| match item {
        ArrayExpressionElement::ArrayExpression(list) => {
            string_value(list.elements.first()?.as_expression()?)
        }
        item => string_value(item.as_expression()?),
    });
    items.collect()
}

/// Whether `local` is the export `name` of `module` in this file.
pub fn is_imported_as(program: &Program, module: &str, name: &str, local: &str) -> bool {
    program.body.iter().any(|statement| match statement {
        Statement::ImportDeclaration(import) => {
            let mut specifiers = import.specifiers.iter().flatten();
            import.source.value == module
                && specifiers.any(|specifier| match specifier {
                    ImportDeclarationSpecifier::ImportSpecifier(specifier) => {
                        specifier.local.name == local && specifier.imported.name() == name
                    }
                    _ => false,
                })
        }
        Statement::VariableDeclaration(declaration) => {
            declaration.declarations.iter().any(|declarator| {
                let BindingPattern::ObjectPattern(pattern) = &declarator.id else {
                    return false;
                };
                let is_binding = |property: &BindingProperty| {
                    let key = property.key.static_name();
                    let value = property.value.get_identifier_name();
                    key.is_some_and(|key| key == name) && value.is_some_and(|value| value == local)
                };
                declarator.init.as_ref().and_then(required) == Some(module)
                    && pattern.properties.iter().any(is_binding)
            })
        }
        _ => false,
    })
}

/// The specifier in `require('a')`.
fn required<'e>(expression: &'e Expression) -> Option<&'e str> {
    let Expression::CallExpression(call) = expression else {
        return None;
    };
    let is_require = call.callee.is_specific_id("require");
    string_value(
        call.arguments
            .first()
            .filter(|_| is_require)?
            .as_expression()?,
    )
}
