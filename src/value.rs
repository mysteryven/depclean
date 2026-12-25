//! Reads configuration files. depcheck executes the ones written in JavaScript;
//! this evaluates the parts of them that are constant.

use std::{collections::HashMap, path::Path};

use oxc_ast::ast::*;
use oxc_span::SourceType;
use serde_json::{Map, Value};

use crate::scan;

/// Reads a configuration file, by its extension or else its content.
/// Gives `None` if it isn't valid.
pub fn parse_config(path: &Path, source: &str) -> Option<Value> {
    let extension = path.extension().and_then(|extension| extension.to_str());
    match extension {
        Some("js" | "cjs" | "mjs" | "ts" | "cts" | "mts") => parse_module(source),
        _ => parse_json(source)
            .or_else(|| parse_yaml(source))
            .or_else(|| parse_module(source)),
    }
}

/// Accepts JSON5, which includes comments and trailing commas.
pub fn parse_json(source: &str) -> Option<Value> {
    let source = source.trim_start_matches('\u{feff}');
    serde_json::from_str(source)
        .ok()
        .or_else(|| json5::from_str(source).ok())
}

pub fn parse_yaml(source: &str) -> Option<Value> {
    serde_yaml_ng::from_str(source).ok()
}

/// The value a module exports. Whatever isn't constant is left out.
pub fn parse_module(source: &str) -> Option<Value> {
    let read = |program: &Program| Evaluator::new(program).exports(program);
    [SourceType::mjs().with_jsx(true), SourceType::ts()]
        .into_iter()
        .find_map(|source_type| scan::parse(source, source_type, read).ok())
        .flatten()
}

struct Evaluator<'p, 'a> {
    /// Initial values of the top-level variables.
    variables: HashMap<&'p str, &'p Expression<'a>>,
    functions: HashMap<&'p str, &'p FunctionBody<'a>>,
}

/// Guards against variables that refer to each other.
const MAX_DEPTH: usize = 64;

impl<'p, 'a> Evaluator<'p, 'a> {
    fn new(program: &'p Program<'a>) -> Self {
        let mut evaluator = Self {
            variables: HashMap::new(),
            functions: HashMap::new(),
        };
        for statement in &program.body {
            evaluator.declare(statement);
        }
        evaluator
    }

    fn declare(&mut self, statement: &'p Statement<'a>) {
        match statement {
            Statement::VariableDeclaration(declaration) => {
                for declarator in &declaration.declarations {
                    if let (Some(name), Some(init)) =
                        (declarator.id.get_identifier_name(), &declarator.init)
                    {
                        self.variables.insert(name.as_str(), init);
                    }
                }
            }
            Statement::FunctionDeclaration(function) => {
                if let (Some(id), Some(body)) = (&function.id, &function.body) {
                    self.functions.insert(id.name.as_str(), body);
                }
            }
            _ => {}
        }
    }

    fn exports(&self, program: &'p Program<'a>) -> Option<Value> {
        let mut exports = None;
        for statement in &program.body {
            match statement {
                Statement::ExportDefaultDeclaration(export) => {
                    exports = match &export.declaration {
                        ExportDefaultDeclarationKind::FunctionDeclaration(function) => function
                            .body
                            .as_ref()
                            .and_then(|body| self.returned(body, MAX_DEPTH)),
                        declaration => declaration
                            .as_expression()
                            .and_then(|expression| self.evaluate(expression, MAX_DEPTH)),
                    };
                }
                Statement::ExpressionStatement(statement) => {
                    self.assign_exports(&statement.expression, &mut exports);
                }
                _ => {}
            }
        }
        exports
    }

    /// Handles `module.exports = a`, `exports.a = b` and `module.exports.a = b`.
    fn assign_exports(&self, expression: &'p Expression<'a>, exports: &mut Option<Value>) {
        let Expression::AssignmentExpression(assignment) = expression else {
            return;
        };
        let AssignmentTarget::StaticMemberExpression(target) = &assignment.left else {
            return;
        };
        if is_module_exports(target) {
            *exports = self.evaluate(&assignment.right, MAX_DEPTH);
            return;
        }
        let is_exports = match &target.object {
            Expression::Identifier(object) => object.name == "exports",
            Expression::StaticMemberExpression(object) => is_module_exports(object),
            _ => false,
        };
        if is_exports {
            if let Some(value) = self.evaluate(&assignment.right, MAX_DEPTH) {
                let exports = exports.get_or_insert_with(|| Value::Object(Map::new()));
                if let Value::Object(map) = exports {
                    map.insert(target.property.name.to_string(), value);
                }
            }
        }
    }

    fn evaluate(&self, expression: &'p Expression<'a>, depth: usize) -> Option<Value> {
        let depth = depth.checked_sub(1)?;
        match expression {
            Expression::StringLiteral(literal) => literal.value.as_str().map(Value::from),
            Expression::TemplateLiteral(template) => match template.quasis.as_slice() {
                [quasi] => quasi.value.cooked.as_ref()?.as_str().map(Value::from),
                _ => None,
            },
            Expression::BooleanLiteral(literal) => Some(literal.value.into()),
            Expression::NumericLiteral(literal) => Some(literal.value.into()),
            Expression::NullLiteral(_) => Some(Value::Null),
            Expression::RegExpLiteral(_) => Some(Value::Object(Map::new())),
            Expression::Identifier(identifier) => {
                let name = identifier.name.as_str();
                match self.variables.get(name) {
                    Some(value) => self.evaluate(value, depth),
                    None => self.returned(self.functions.get(name)?, depth),
                }
            }
            Expression::ArrayExpression(array) => {
                let mut items = Vec::new();
                for element in &array.elements {
                    match element {
                        ArrayExpressionElement::SpreadElement(spread) => {
                            if let Some(Value::Array(spread)) =
                                self.evaluate(&spread.argument, depth)
                            {
                                items.extend(spread);
                            }
                        }
                        element => items.extend(
                            element
                                .as_expression()
                                .and_then(|element| self.evaluate(element, depth)),
                        ),
                    }
                }
                Some(Value::Array(items))
            }
            Expression::ObjectExpression(object) => {
                let mut map = Map::new();
                for property in &object.properties {
                    match property {
                        ObjectPropertyKind::SpreadProperty(spread) => {
                            if let Some(Value::Object(spread)) =
                                self.evaluate(&spread.argument, depth)
                            {
                                map.extend(spread);
                            }
                        }
                        ObjectPropertyKind::ObjectProperty(property) => {
                            let key = property.key.static_name();
                            let key = key.as_ref().and_then(|key| key.as_str());
                            let value = self.evaluate(&property.value, depth);
                            if let (Some(key), Some(value)) = (key, value) {
                                map.insert(key.to_string(), value);
                            }
                        }
                    }
                }
                Some(Value::Object(map))
            }
            // Either side may be used, so prefer the one that is known.
            Expression::ConditionalExpression(conditional) => self
                .evaluate(&conditional.consequent, depth)
                .or_else(|| self.evaluate(&conditional.alternate, depth)),
            Expression::LogicalExpression(logical) => self
                .evaluate(&logical.right, depth)
                .or_else(|| self.evaluate(&logical.left, depth)),
            Expression::TSAsExpression(expression) => self.evaluate(&expression.expression, depth),
            Expression::TSSatisfiesExpression(expression) => {
                self.evaluate(&expression.expression, depth)
            }
            Expression::AwaitExpression(expression) => self.evaluate(&expression.argument, depth),
            Expression::ArrowFunctionExpression(function) => match &function.body {
                ArrowFunctionBody::FunctionBody(body) => self.returned(body, depth),
                body => self.evaluate(body.as_expression()?, depth),
            },
            Expression::FunctionExpression(function) => {
                self.returned(function.body.as_ref()?, depth)
            }
            Expression::CallExpression(call) => self.call(call, depth),
            Expression::StaticMemberExpression(member) => self
                .evaluate(&member.object, depth)?
                .get(member.property.name.as_str())
                .cloned(),
            _ => None,
        }
    }

    fn call(&self, call: &'p CallExpression<'a>, depth: usize) -> Option<Value> {
        let first = call
            .arguments
            .first()
            .and_then(|argument| argument.as_expression());
        match &call.callee {
            Expression::StaticMemberExpression(callee) => {
                // `require.resolve("a")` is a path into the package.
                let is_require = matches!(&callee.object, Expression::Identifier(object) if object.name == "require");
                (is_require && callee.property.name == "resolve")
                    .then(|| self.evaluate(first?, depth))?
            }
            Expression::Identifier(callee) if callee.name == "require" => None,
            // Helpers like `defineConfig` return their argument.
            _ => self.evaluate(first?, depth).filter(Value::is_object),
        }
    }

    /// What the function returns at its end.
    fn returned(&self, body: &'p FunctionBody<'a>, depth: usize) -> Option<Value> {
        body.statements
            .iter()
            .rev()
            .find_map(|statement| match statement {
                Statement::ReturnStatement(statement) => {
                    self.evaluate(statement.argument.as_ref()?, depth)
                }
                _ => None,
            })
    }
}

fn is_module_exports(member: &StaticMemberExpression) -> bool {
    member.property.name == "exports"
        && matches!(&member.object, Expression::Identifier(object) if object.name == "module")
}

/// A string, or the strings of an array.
pub fn strings(value: Option<&Value>) -> Vec<&str> {
    match value {
        Some(Value::String(string)) => vec![string],
        Some(Value::Array(items)) => items.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn modules() {
        let cases = [
            (
                "module.exports = { a: ['b', `c`] }",
                json!({ "a": ["b", "c"] }),
            ),
            (
                "exports.a = 1; module.exports.b = 'c'",
                json!({ "a": 1.0, "b": "c" }),
            ),
            (
                "export default defineConfig({ a: 'b' })",
                json!({ "a": "b" }),
            ),
            (
                "const a = ['b']; const c = { a, d: [...a, 'e'] }; module.exports = { ...c }",
                json!({ "a": ["b"], "d": ["b", "e"] }),
            ),
            (
                "module.exports = (env) => ({ a: require.resolve('b'), c: env.d })",
                json!({ "a": "b" }),
            ),
            (
                "module.exports = function () { const a = 1; return { b: 'c' } }",
                json!({ "b": "c" }),
            ),
            ("export default { a: 'b' } satisfies C", json!({ "a": "b" })),
            (
                "const a = b, b = a; module.exports = { a, c: 'd' }",
                json!({ "c": "d" }),
            ),
        ];
        for (source, expected) in cases {
            assert_eq!(parse_module(source), Some(expected), "{source}");
        }
        assert_eq!(parse_module("module.exports = {"), None);
        assert_eq!(parse_module("console.log(1)"), None);
    }
}
