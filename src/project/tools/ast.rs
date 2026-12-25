//! Reads the code of configuration files, for what their value doesn't show.

use std::collections::HashSet;

use oxc_ast::ast::Program;
use oxc_ast::ast::*;
use oxc_ast_visit::{walk, Visit};
use serde_json::Value;

use super::ConfigFile;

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

/// The options in calls of what these modules export, such as plugins.
pub fn options_of(program: &Program, file: &ConfigFile, modules: &[&str]) -> Vec<Value> {
    let is_wanted = |source: &str| {
        let mut modules = modules.iter();
        modules.any(|module| {
            let rest = source.strip_prefix(module);
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })
    };
    let mut names = HashSet::new();
    for statement in &program.body {
        match statement {
            Statement::ImportDeclaration(import)
                if import.source.value.as_str().is_some_and(is_wanted) =>
            {
                let specifiers = import.specifiers.iter().flatten();
                names.extend(specifiers.map(|specifier| specifier.local().name.as_str()));
            }
            Statement::VariableDeclaration(declaration) => {
                for declarator in &declaration.declarations {
                    let source = declarator.init.as_ref().and_then(required);
                    let name = declarator.id.get_identifier_name();
                    let name = name.filter(|_| source.is_some_and(is_wanted));
                    names.extend(name.map(|name| name.as_str()));
                }
            }
            _ => {}
        }
    }
    let is_wanted = |name: &str| names.contains(name);
    collect(program, file, Wanted::Call(&is_wanted))
}

/// The value of `export const name` or `exports.name`.
pub fn exported(program: &Program, file: &ConfigFile, name: &str) -> Option<Value> {
    program.body.iter().find_map(|statement| match statement {
        Statement::ExportDeclaration(export) => {
            let Declaration::VariableDeclaration(declaration) = &export.declaration else {
                return None;
            };
            let mut declarators = declaration.declarations.iter();
            let declarator = declarators.find(|declarator| {
                let id = declarator.id.get_identifier_name();
                id.is_some_and(|id| id == name)
            })?;
            file.evaluate(program, declarator.init.as_ref()?)
        }
        Statement::ExpressionStatement(statement) => {
            let Expression::AssignmentExpression(assignment) = &statement.expression else {
                return None;
            };
            let member = assignment.left.as_member_expression()?;
            let is_exports = member.object().is_specific_id("exports")
                || member
                    .object()
                    .as_member_expression()
                    .is_some_and(|object| object.is_specific_member_access("module", "exports"));
            let is_wanted = is_exports && member.static_property_name()? == name;
            is_wanted.then(|| file.evaluate(program, &assignment.right))?
        }
        _ => None,
    })
}

/// The values of all properties with this name.
pub fn values_of(program: &Program, file: &ConfigFile, key: &str) -> Vec<Value> {
    collect(program, file, Wanted::Property(key))
}

/// The options in `a.method({ ... })`.
pub fn method_options(program: &Program, file: &ConfigFile, method: &str) -> Vec<Value> {
    collect(program, file, Wanted::Method(method))
}

/// The options in `name(a, { ... })`.
pub fn second_arguments(program: &Program, file: &ConfigFile, name: &str) -> Vec<Value> {
    collect(program, file, Wanted::Second(name))
}

/// All strings in the code.
pub fn all_strings(program: &Program) -> Vec<String> {
    struct Strings(Vec<String>);
    impl<'a> Visit<'a> for Strings {
        fn visit_string_literal(&mut self, literal: &StringLiteral<'a>) {
            self.0.extend(literal.value.as_str().map(String::from));
        }
    }
    let mut strings = Strings(Vec::new());
    strings.visit_program(program);
    strings.0
}

enum Wanted<'w> {
    Call(&'w dyn Fn(&str) -> bool),
    Method(&'w str),
    /// The second argument of a function.
    Second(&'w str),
    Property(&'w str),
}

/// Goes through all of the code, as configurations can be built in many ways.
struct Collector<'f, 'a> {
    program: &'f Program<'a>,
    file: &'f ConfigFile<'f>,
    wanted: Wanted<'f>,
    found: Vec<Value>,
}

fn collect(program: &Program, file: &ConfigFile, wanted: Wanted) -> Vec<Value> {
    let mut collector = Collector {
        program,
        file,
        wanted,
        found: Vec::new(),
    };
    collector.visit_program(program);
    collector.found
}

impl Collector<'_, '_> {
    fn add(&mut self, value: Option<&Expression>) {
        let value = value.and_then(|value| self.file.evaluate(self.program, value));
        self.found.push(value.unwrap_or_default());
    }
}

impl<'a> Visit<'a> for Collector<'_, 'a> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let is_wanted = match (&self.wanted, &call.callee) {
            (Wanted::Call(is_wanted), Expression::Identifier(name)) => is_wanted(&name.name),
            (Wanted::Method(method), Expression::StaticMemberExpression(member)) => {
                member.property.name == *method
            }
            _ => false,
        };
        if is_wanted {
            self.add(call.arguments.first().and_then(Argument::as_expression));
        }
        if matches!(self.wanted, Wanted::Second(name) if call.callee.is_specific_id(name)) {
            self.add(call.arguments.get(1).and_then(Argument::as_expression));
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
        if matches!(self.wanted, Wanted::Property(key) if key_of(property).as_deref() == Some(key))
        {
            self.add(Some(&property.value));
        }
        walk::walk_object_property(self, property);
    }
}
