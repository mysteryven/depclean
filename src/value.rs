//! Reads configuration files. depcheck executes the ones written in JavaScript;
//! this evaluates the parts of them that are constant.

use std::{cell::Cell, collections::HashMap, fs, path::Path, rc::Rc};

use oxc_ast::ast::*;
use oxc_span::SourceType;
use serde_json::{Map, Value};

/// The key of the pattern in the value of a regular expression.
pub const REGEX: &str = "$regex";

use crate::{package::resolve_module, project::path, scan, toml};

/// Reads a configuration file. The extension only decides what to try first.
/// Gives `None` if it isn't valid.
pub fn parse_config(path: &Path, source: &str) -> Option<Value> {
    parse_config_at(path, source, Limits::default())
}

/// The same, but properties that aren't constant are there as `null`.
pub fn parse_config_with_unknown(path: &Path, source: &str) -> Option<Value> {
    let limits = Limits {
        keeps_unknown: true,
        ..Limits::default()
    };
    parse_config_at(path, source, limits)
}

#[derive(Clone, Copy)]
struct Limits {
    /// How many more files to follow `require` into.
    files: usize,
    keeps_unknown: bool,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            files: MAX_FILES,
            keeps_unknown: false,
        }
    }
}

fn parse_config_at(path: &Path, source: &str, limits: Limits) -> Option<Value> {
    let extension = path.extension().and_then(|extension| extension.to_str());
    match extension {
        // depcheck reads JSON and YAML whatever the extension.
        Some("js" | "cjs" | "mjs" | "ts" | "cts" | "mts") => parse_module_at(path, source, limits)
            .or_else(|| parse_json(source))
            .or_else(|| parse_yaml(source).filter(Value::is_object)),
        Some("toml") => toml::parse(source),
        _ => parse_json(source)
            .or_else(|| parse_yaml(source))
            .or_else(|| parse_module_at(path, source, limits)),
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
    let mut value: serde_yaml_ng::Value = serde_yaml_ng::from_str(source).ok()?;
    // `<<: *a` includes the entries of `a`.
    let _ = value.apply_merge();
    Some(from_yaml(value))
}

/// Drops tags such as `!Ref`, which JSON has no equivalent for.
fn from_yaml(value: serde_yaml_ng::Value) -> Value {
    use serde_yaml_ng::Value as Yaml;
    match value {
        Yaml::Sequence(items) => items.into_iter().map(from_yaml).collect(),
        Yaml::Mapping(map) => {
            let entries = map.into_iter().filter_map(|(key, value)| {
                let key = match from_yaml(key) {
                    Value::String(key) => key,
                    key @ (Value::Number(_) | Value::Bool(_)) => key.to_string(),
                    _ => return None,
                };
                Some((key, from_yaml(value)))
            });
            Value::Object(entries.collect())
        }
        Yaml::Tagged(tagged) => from_yaml(tagged.value),
        value => serde_json::to_value(value).unwrap_or_default(),
    }
}

/// The value a module exports. Whatever isn't constant is left out.
pub fn parse_module(path: &Path, source: &str) -> Option<Value> {
    parse_module_at(path, source, Limits::default())
}

fn parse_module_at(path: &Path, source: &str, limits: Limits) -> Option<Value> {
    let read = |program: &Program| Evaluator::new(program, path, limits).exports(program);
    [SourceType::mjs().with_jsx(true), SourceType::ts()]
        .into_iter()
        .find_map(|source_type| scan::parse(source, source_type, read).ok())
        .flatten()
}

/// The value of an expression in a module, without what isn't constant.
pub fn evaluate(program: &Program, path: &Path, expression: &Expression) -> Option<Value> {
    Evaluator::new(program, path, Limits::default()).evaluate(expression, MAX_DEPTH)
}

#[derive(Clone)]
struct Evaluator<'p, 'a> {
    path: &'p Path,
    limits: Limits,
    /// How many more steps to take.
    budget: Rc<Cell<usize>>,
    /// What the names in scope stand for.
    names: HashMap<&'p str, Binding<'p, 'a>>,
    /// Changes made to variables after their declaration.
    changes: HashMap<&'p str, Vec<Change<'p, 'a>>>,
}

#[derive(Clone, Copy)]
enum Binding<'p, 'a> {
    Value(&'p Expression<'a>),
    Function(&'p Function<'a>),
    /// The default export of another file.
    Import(&'p str),
    Unknown,
}

#[derive(Clone)]
struct Change<'p, 'a> {
    /// The property that changes: `b`, `c` for `a.b.c.push(d)`.
    path: Vec<&'p str>,
    kind: ChangeKind<'p, 'a>,
}

#[derive(Clone, Copy)]
enum ChangeKind<'p, 'a> {
    Assign(&'p Expression<'a>),
    Push(&'p [Argument<'a>]),
    Unshift(&'p [Argument<'a>]),
}

/// These guard against values that refer to themselves.
const MAX_DEPTH: usize = 64;
const MAX_STEPS: usize = 100_000;
const MAX_FILES: usize = 8;

impl<'p, 'a> Evaluator<'p, 'a> {
    fn new(program: &'p Program<'a>, path: &'p Path, limits: Limits) -> Self {
        let mut evaluator = Self {
            path,
            limits,
            budget: Rc::new(Cell::new(MAX_STEPS)),
            names: HashMap::new(),
            changes: HashMap::new(),
        };
        evaluator.declare(&program.body);
        evaluator
    }

    fn take_steps(&self, count: usize) -> Option<()> {
        self.budget.set(self.budget.get().checked_sub(count)?);
        Some(())
    }

    fn bind(&mut self, name: &'p str, binding: Binding<'p, 'a>) {
        self.names.insert(name, binding);
        self.changes.remove(name);
    }

    fn declare(&mut self, statements: &'p [Statement<'a>]) {
        for statement in statements {
            self.declare_statement(statement);
        }
    }

    fn declare_statement(&mut self, statement: &'p Statement<'a>) {
        match statement {
            Statement::VariableDeclaration(declaration) => {
                for declarator in &declaration.declarations {
                    if let Some(name) = declarator.id.get_identifier_name() {
                        let value = declarator.init.as_ref();
                        let binding = value.map_or(Binding::Unknown, Binding::Value);
                        self.bind(name.as_str(), binding);
                    }
                }
            }
            Statement::FunctionDeclaration(function) => {
                if let Some(id) = &function.id {
                    self.bind(id.name.as_str(), Binding::Function(function));
                }
            }
            Statement::ImportDeclaration(import) => {
                let Some(source) = import.source.value.as_str() else {
                    return;
                };
                for specifier in import.specifiers.iter().flatten() {
                    let is_default = matches!(
                        specifier,
                        ImportDeclarationSpecifier::ImportDefaultSpecifier(_)
                    );
                    if is_default {
                        let name = specifier.local().name.as_str();
                        self.bind(name, Binding::Import(source));
                    }
                }
            }
            Statement::ExpressionStatement(statement) => self.add_change(&statement.expression),
            Statement::BlockStatement(block) => self.declare(&block.body),
            Statement::IfStatement(statement) => {
                self.declare_statement(&statement.consequent);
                if let Some(alternate) = &statement.alternate {
                    self.declare_statement(alternate);
                }
            }
            _ => {}
        }
    }

    /// Handles `a.b = c`, `a.b.push(c)` and `a.b.unshift(c)`.
    fn add_change(&mut self, expression: &'p Expression<'a>) {
        let (target, kind) = match expression {
            Expression::AssignmentExpression(assignment) => {
                let AssignmentTarget::StaticMemberExpression(target) = &assignment.left else {
                    return;
                };
                (member_path(target), ChangeKind::Assign(&assignment.right))
            }
            Expression::CallExpression(call) => {
                let Expression::StaticMemberExpression(callee) = &call.callee else {
                    return;
                };
                let kind = match callee.property.name.as_str() {
                    "push" => ChangeKind::Push(&call.arguments),
                    "unshift" => ChangeKind::Unshift(&call.arguments),
                    _ => return,
                };
                let target = match &callee.object {
                    Expression::StaticMemberExpression(target) => member_path(target),
                    Expression::Identifier(name) => Some((name.name.as_str(), Vec::new())),
                    _ => None,
                };
                (target, kind)
            }
            _ => return,
        };
        if let Some((name, path)) = target {
            let changes = self.changes.entry(name).or_default();
            changes.push(Change { path, kind });
        }
    }

    fn exports(&self, program: &'p Program<'a>) -> Option<Value> {
        let mut exports = None;
        for statement in &program.body {
            match statement {
                Statement::ExportDefaultDeclaration(export) => {
                    exports = match &export.declaration {
                        ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
                            self.returned_by(function, MAX_DEPTH)
                        }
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

    /// The items of an array, or the arguments of a call.
    fn evaluate_all<T>(&self, items: &'p [T], depth: usize) -> Vec<Value>
    where
        T: MaybeSpread<'a>,
    {
        let mut values = Vec::new();
        for item in items {
            match item.get() {
                Item::Spread(argument) => {
                    if let Some(Value::Array(spread)) = self.evaluate(argument, depth) {
                        values.extend(spread);
                    }
                }
                Item::Expression(item) => values.extend(self.evaluate(item, depth)),
                Item::Hole => {}
            }
        }
        values
    }

    fn evaluate(&self, expression: &'p Expression<'a>, depth: usize) -> Option<Value> {
        let depth = depth.checked_sub(1)?;
        self.take_steps(1)?;
        match expression {
            Expression::StringLiteral(literal) => literal.value.as_str().map(Value::from),
            Expression::TemplateLiteral(template) => match template.quasis.as_slice() {
                [quasi] => quasi.value.cooked.as_ref()?.as_str().map(Value::from),
                quasis => {
                    let mut text = String::new();
                    for (index, quasi) in quasis.iter().enumerate() {
                        text += quasi.value.cooked.as_ref()?.as_str()?;
                        if let Some(expression) = template.expressions.get(index) {
                            text += self.evaluate(expression, depth)?.as_str()?;
                        }
                    }
                    Some(text.into())
                }
            },
            Expression::BooleanLiteral(literal) => Some(literal.value.into()),
            Expression::NumericLiteral(literal) => Some(literal.value.into()),
            Expression::NullLiteral(_) => Some(Value::Null),
            Expression::RegExpLiteral(literal) => {
                let pattern = literal.regex.pattern.text.to_string();
                Some(serde_json::json!({ REGEX: pattern }))
            }
            Expression::Identifier(identifier) if identifier.name == "__dirname" => self.dir(),
            Expression::Identifier(identifier) => self.variable(identifier.name.as_str(), depth),
            // `import.meta.dirname`
            Expression::StaticMemberExpression(member)
                if member.property.name == "dirname"
                    && matches!(member.object, Expression::ImportMeta(_)) =>
            {
                self.dir()
            }
            Expression::ArrayExpression(array) => {
                Some(Value::Array(self.evaluate_all(&array.elements, depth)))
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
                            let key = match property.key.static_name() {
                                Some(name) => name.as_str().map(String::from),
                                None => property.key.as_expression().and_then(|key| {
                                    let key = self.evaluate(key, depth)?;
                                    key.as_str().map(String::from)
                                }),
                            };
                            let value = self.evaluate(&property.value, depth);
                            let unknown = self.limits.keeps_unknown.then_some(Value::Null);
                            if let (Some(key), Some(value)) = (key, value.or(unknown)) {
                                map.insert(key, value);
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
            Expression::ParenthesizedExpression(expression) => {
                self.evaluate(&expression.expression, depth)
            }
            Expression::AwaitExpression(expression) => self.evaluate(&expression.argument, depth),
            Expression::ArrowFunctionExpression(function) => match &function.body {
                ArrowFunctionBody::FunctionBody(body) => {
                    self.returned(&function.params, body, depth)
                }
                body => self
                    .enter(&function.params, &[])?
                    .evaluate(body.as_expression()?, depth),
            },
            Expression::FunctionExpression(function) => self.returned_by(function, depth),
            Expression::CallExpression(call) => self.call(call, depth),
            Expression::StaticMemberExpression(member) => self
                .evaluate(&member.object, depth)?
                .get(member.property.name.as_str())
                .cloned(),
            _ => None,
        }
    }

    fn variable(&self, name: &str, depth: usize) -> Option<Value> {
        let value = match self.names.get(name) {
            Some(Binding::Value(value)) => self.evaluate(value, depth),
            Some(Binding::Function(function)) => self.returned_by(function, depth),
            Some(Binding::Import(source)) => self.load(source),
            Some(Binding::Unknown) | None => None,
        };
        let Some(changes) = self.changes.get(name) else {
            return value;
        };
        let mut value = value.unwrap_or_default();
        for change in changes {
            let target = change.path.iter().try_fold(&mut value, |value, key| {
                if value.is_null() {
                    *value = Value::Object(Map::new());
                }
                let map = value.as_object_mut()?;
                Some(map.entry(*key).or_insert(Value::Null))
            });
            let Some(target) = target else {
                continue;
            };
            match change.kind {
                ChangeKind::Assign(new) => {
                    if let Some(new) = self.evaluate(new, depth) {
                        *target = new;
                    }
                }
                ChangeKind::Push(new) | ChangeKind::Unshift(new) => {
                    if target.is_null() {
                        *target = Value::Array(Vec::new());
                    }
                    if let Value::Array(items) = target {
                        let is_push = matches!(change.kind, ChangeKind::Push(_));
                        let start = if is_push { items.len() } else { 0 };
                        items.splice(start..start, self.evaluate_all(new, depth));
                    }
                }
            }
        }
        Some(value)
    }

    fn call(&self, call: &'p CallExpression<'a>, depth: usize) -> Option<Value> {
        let arguments = || self.evaluate_all(&call.arguments, depth);
        match &call.callee {
            Expression::Identifier(callee) if callee.name == "require" => {
                let source = arguments().into_iter().next()?;
                return self.load(source.as_str()?);
            }
            Expression::Identifier(callee)
                if matches!(callee.name.as_str(), "join" | "resolve")
                    && !self.names.contains_key(callee.name.as_str()) =>
            {
                return join_paths(call, &arguments());
            }
            Expression::StaticMemberExpression(callee) => {
                let is_object = |name: &str| matches!(&callee.object, Expression::Identifier(object) if object.name == name);
                match callee.property.name.as_str() {
                    // A path into the package.
                    "resolve" if is_object("require") => return arguments().into_iter().next(),
                    "join" | "resolve" if is_object("path") => {
                        return join_paths(call, &arguments());
                    }
                    "filter" | "sort" | "reverse" => return self.evaluate(&callee.object, depth),
                    "concat" => {
                        let object = self.evaluate(&callee.object, depth);
                        let mut items = object.unwrap_or_default().as_array()?.clone();
                        for argument in arguments() {
                            match argument {
                                Value::Array(more) => items.extend(more),
                                item => items.push(item),
                            }
                        }
                        return Some(Value::Array(items));
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        // Helpers like `defineConfig` return their argument, and those like
        // `merge` combine them.
        let (objects, others): (Vec<_>, Vec<_>) =
            arguments().into_iter().partition(Value::is_object);
        let lists = others.into_iter().filter(Value::is_array);
        objects
            .into_iter()
            .reduce(merge)
            .or_else(|| lists.reduce(merge))
    }

    fn dir(&self) -> Option<Value> {
        Some(path::to_text(self.path.parent()?).into())
    }

    /// Reads another file of the project.
    fn load(&self, source: &str) -> Option<Value> {
        if !source.starts_with('.') {
            return None;
        }
        let limits = Limits {
            files: self.limits.files.checked_sub(1)?,
            ..self.limits
        };
        self.take_steps(MAX_STEPS / 100)?;
        let path = resolve_module(&self.path.parent()?.join(source))?;
        parse_config_at(&path, &fs::read_to_string(&path).ok()?, limits)
    }

    fn returned_by(&self, function: &'p Function<'a>, depth: usize) -> Option<Value> {
        self.returned(&function.params, function.body.as_ref()?, depth)
    }

    /// The scope of a function.
    fn enter(&self, params: &'p FormalParameters<'a>, body: &'p [Statement<'a>]) -> Option<Self> {
        self.take_steps(self.names.len())?;
        let mut scope = self.clone();
        for param in &params.items {
            if let Some(name) = param.pattern.get_identifier_name() {
                scope.bind(name.as_str(), Binding::Unknown);
            }
        }
        scope.declare(body);
        Some(scope)
    }

    /// What a function returns at its end, or else passes to `config.set`.
    fn returned(
        &self,
        params: &'p FormalParameters<'a>,
        body: &'p FunctionBody<'a>,
        depth: usize,
    ) -> Option<Value> {
        let scope = self.enter(params, &body.statements)?;
        let mut statements = body.statements.iter().rev();
        statements.find_map(|statement| match statement {
            Statement::ReturnStatement(statement) => {
                scope.evaluate(statement.argument.as_ref()?, depth)
            }
            Statement::ExpressionStatement(statement) => {
                let Expression::CallExpression(call) = &statement.expression else {
                    return None;
                };
                let Expression::StaticMemberExpression(callee) = &call.callee else {
                    return None;
                };
                let argument = call.arguments.first()?.as_expression()?;
                (callee.property.name == "set").then(|| scope.evaluate(argument, depth))?
            }
            _ => None,
        })
    }
}

enum Item<'p, 'a> {
    Expression(&'p Expression<'a>),
    Spread(&'p Expression<'a>),
    Hole,
}

trait MaybeSpread<'a> {
    fn get(&self) -> Item<'_, 'a>;
}

impl<'a> MaybeSpread<'a> for Argument<'a> {
    fn get(&self) -> Item<'_, 'a> {
        match self {
            Self::SpreadElement(spread) => Item::Spread(&spread.argument),
            argument => argument
                .as_expression()
                .map_or(Item::Hole, Item::Expression),
        }
    }
}

impl<'a> MaybeSpread<'a> for ArrayExpressionElement<'a> {
    fn get(&self) -> Item<'_, 'a> {
        match self {
            Self::SpreadElement(spread) => Item::Spread(&spread.argument),
            element => element.as_expression().map_or(Item::Hole, Item::Expression),
        }
    }
}

/// The path that `path.join` or `path.resolve` gives, if all parts of it are known.
fn join_paths(call: &CallExpression, parts: &[Value]) -> Option<Value> {
    if call.arguments.len() != parts.len() {
        return None;
    }
    let mut parts = parts.iter();
    let first = parts.next()?.as_str()?.to_string();
    let path = parts.try_fold(first, |path, part| {
        // Some write `path.join(__dirname, '/a')`.
        let part = part.as_str()?.trim_start_matches('/');
        Some(path::join(&path, part))
    });
    path.map(Value::from)
}

/// Combines two configurations. Lists are joined.
fn merge(first: Value, second: Value) -> Value {
    match (first, second) {
        (Value::Object(mut first), Value::Object(second)) => {
            for (key, value) in second {
                let value = match first.remove(&key) {
                    Some(old) => merge(old, value),
                    None => value,
                };
                first.insert(key, value);
            }
            Value::Object(first)
        }
        (Value::Array(mut first), Value::Array(second)) => {
            first.extend(second);
            Value::Array(first)
        }
        (first, Value::Null) => first,
        (_, second) => second,
    }
}

/// Splits `a.b.c` into `a` and `[b, c]`.
fn member_path<'p>(member: &'p StaticMemberExpression) -> Option<(&'p str, Vec<&'p str>)> {
    let (name, mut path) = match &member.object {
        Expression::Identifier(object) => (object.name.as_str(), Vec::new()),
        Expression::StaticMemberExpression(object) => member_path(object)?,
        _ => return None,
    };
    path.push(member.property.name.as_str());
    Some((name, path))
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

    fn parse(source: &str) -> Option<Value> {
        parse_module(Path::new("/a/a.js"), source)
    }

    #[test]
    fn yaml() {
        let source = "a: !Ref b\n1: &c { d: e }\nf:\n  <<: *c";
        let expected = json!({ "a": "b", "1": { "d": "e" }, "f": { "d": "e" } });
        assert_eq!(parse_yaml(source), Some(expected));
    }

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
                "module.exports = { a: (b) => { b.c.push('d', ...e); if (f) { b.g = 'h' } return b } }",
                json!({ "a": { "c": ["d"], "g": "h" } }),
            ),
            (
                "const a = { b: ['c'] }; a.b.unshift('d'); module.exports = merge(a, { b: ['e'] }, f)",
                json!({ "b": ["d", "c", "e"] }),
            ),
            (
                "module.exports = function (a) { a.set({ b: [c && 'd'].filter(Boolean) }) }",
                json!({ "b": ["d"] }),
            ),
            (
                "const a = { b: 1 }; module.exports = (a) => { const c = 'd'; return { a, c } }",
                json!({ "c": "d" }),
            ),
            (
                "module.exports = { [path.join(__dirname, '../b')]: `${join('c', 'd')}/e`, f: join(g, 'h') }",
                json!({ "/b": "c/d/e" }),
            ),
            (
                "const a = b, b = a; module.exports = { a, c: 'd' }",
                json!({ "c": "d" }),
            ),
        ];
        for (source, expected) in cases {
            assert_eq!(parse(source), Some(expected), "{source}");
        }
        assert_eq!(parse("module.exports = {"), None);
        assert_eq!(parse("console.log(1)"), None);
        // This would take forever without a limit.
        let nested: String = (1..60)
            .map(|i| format!("const a{i} = [a{}, a{}];", i - 1, i - 1))
            .collect();
        parse(&format!("const a0 = 1; {nested} module.exports = a59"));
    }
}
