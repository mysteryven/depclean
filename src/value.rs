//! Reads configuration files. depcheck executes the ones written in JavaScript;
//! this evaluates the parts of them that are constant.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
};

use oxc_ast::ast::*;
use oxc_span::SourceType;
use serde_json::{json, Map, Value};

/// The key of the pattern in the value of a regular expression.
pub const REGEX: &str = "$regex";

use crate::{
    package::resolve_module,
    path::{dirname, join, to_text},
    scan, toml,
};

/// Reads a configuration file. The extension only decides what to try first.
/// Gives `None` if it isn't valid.
pub fn parse_config(path: &Path, source: &str) -> Option<Value> {
    parse_config_at(path, source, Limits::new(&Loaded::default()))
}

/// The values that a configuration can have, as what it is can depend on the mode
/// and such. Properties that aren't constant are there as `null`.
pub fn parse_variants(path: &Path, source: &str, place: Place) -> Vec<Value> {
    let count = Cell::new(1);
    let mut found: Vec<Value> = Vec::new();
    for choice in 0..MAX_VARIANTS {
        if choice >= count.get() {
            break;
        }
        let loaded = Loaded::default();
        let limits = Limits {
            variant: Some(Variant {
                choice,
                count: &count,
                place,
            }),
            find_module: Some(place.find_module),
            ..Limits::new(&loaded)
        };
        let value = parse_config_at(path, source, limits);
        found.extend(value.filter(|value| !found.contains(value)));
    }
    found
}

/// Where a tool reads its configuration.
#[derive(Clone, Copy)]
pub struct Place<'p> {
    /// The directory that it runs in.
    pub cwd: &'p str,
    /// Finds the file for an import of another package of the project.
    pub find_module: FindModule<'p>,
    /// What the tool calls an exported function with.
    pub argument: Option<&'p str>,
}

#[derive(Clone, Copy)]
struct Limits<'l> {
    /// How many more files to follow `require` into.
    files: usize,
    loaded: &'l Loaded,
    variant: Option<Variant<'l>>,
    find_module: Option<FindModule<'l>>,
}

/// Finds the file for an import that isn't a path.
type FindModule<'f> = &'f dyn Fn(&str) -> Option<PathBuf>;

/// What is known about the files of one evaluation.
struct Loaded {
    /// How many more steps to take.
    budget: Cell<usize>,
    /// The file that an import in another file leads to.
    paths: RefCell<HashMap<(PathBuf, String), Option<PathBuf>>>,
    /// What the exports are, given as path and name.
    exports: RefCell<HashMap<(PathBuf, String), Option<Value>>>,
}

impl Default for Loaded {
    fn default() -> Self {
        Self {
            budget: Cell::new(MAX_STEPS),
            paths: RefCell::default(),
            exports: RefCell::default(),
        }
    }
}

/// Which of the possible values to take.
#[derive(Clone, Copy)]
struct Variant<'l> {
    /// What to take where there is a choice.
    choice: usize,
    /// The most that there are to choose from in one place.
    count: &'l Cell<usize>,
    place: Place<'l>,
}

impl<'l> Limits<'l> {
    fn new(loaded: &'l Loaded) -> Self {
        Self {
            files: MAX_DEPTH_OF_FILES,
            loaded,
            variant: None,
            find_module: None,
        }
    }

    /// Gives the indices of `count` things in the order to try them.
    fn choose(&self, count: usize) -> impl Iterator<Item = usize> {
        let start = self.variant.map_or(0, |variant| {
            variant.count.set(variant.count.get().max(count));
            variant.choice
        });
        (0..count).map(move |index| (start + index) % count)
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

/// The values of a file that has several, with `---` between them.
pub fn parse_yaml_documents(source: &str) -> Vec<Value> {
    let mut documents = vec![String::new()];
    for line in source.lines() {
        let is_end = |rest: &str| rest.is_empty() || rest.starts_with(char::is_whitespace);
        if line.strip_prefix("---").is_some_and(is_end) {
            documents.push(String::new());
        } else if let Some(document) = documents.last_mut() {
            document.push_str(line);
            document.push('\n');
        }
    }
    let values = documents.iter().filter_map(|document| parse_yaml(document));
    // Such as what comes before a `---` at the start.
    values.filter(|value| !value.is_null()).collect()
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
    parse_module_at(path, source, Limits::new(&Loaded::default()))
}

/// Like that, with imports that aren't paths.
pub fn parse_module_with(path: &Path, source: &str, find_module: FindModule) -> Option<Value> {
    let loaded = Loaded::default();
    let limits = Limits {
        find_module: Some(find_module),
        ..Limits::new(&loaded)
    };
    parse_module_at(path, source, limits)
}

fn parse_module_at(path: &Path, source: &str, limits: Limits) -> Option<Value> {
    parse_export(path, source, "default", limits)
}

fn parse_export(path: &Path, source: &str, name: &str, limits: Limits) -> Option<Value> {
    let read = |program: &Program| Evaluator::new(program, path, limits).export(program, name);
    [SourceType::mjs().with_jsx(true), SourceType::ts()]
        .into_iter()
        .find_map(|source_type| scan::parse(source, source_type, read).ok())
        .flatten()
}

/// The value of an expression in a module, with `null` for what isn't constant.
pub fn evaluate(
    program: &Program,
    path: &Path,
    place: Place,
    expression: &Expression,
) -> Option<Value> {
    let variant = Variant {
        choice: 0,
        count: &Cell::new(1),
        place,
    };
    let loaded = Loaded::default();
    let limits = Limits {
        variant: Some(variant),
        find_module: Some(place.find_module),
        ..Limits::new(&loaded)
    };
    Evaluator::new(program, path, limits).evaluate(expression, MAX_DEPTH)
}

#[derive(Clone)]
struct Evaluator<'p, 'a> {
    path: &'p Path,
    limits: Limits<'p>,
    /// What the names in scope stand for.
    names: HashMap<&'p str, Binding<'p, 'a>>,
    /// Changes made to variables after their declaration.
    changes: HashMap<&'p str, Vec<Change<'p, 'a>>>,
}

#[derive(Clone)]
enum Binding<'p, 'a> {
    Value(&'p Expression<'a>),
    Function(&'p Function<'a>),
    /// The export of another file with this name.
    Import(&'p str, &'p str),
    /// What a parameter stands for.
    Constant(Rc<Value>),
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
const MAX_DEPTH_OF_FILES: usize = 8;
const MAX_EXPORTS: usize = 100;
const MAX_VARIANTS: usize = 8;

impl<'p, 'a> Evaluator<'p, 'a> {
    fn new(program: &'p Program<'a>, path: &'p Path, limits: Limits<'p>) -> Self {
        let mut evaluator = Self {
            path,
            limits,
            names: HashMap::new(),
            changes: HashMap::new(),
        };
        evaluator.declare(&program.body, MAX_DEPTH);
        evaluator
    }

    fn take_steps(&self, count: usize) -> Option<()> {
        let budget = &self.limits.loaded.budget;
        budget.set(budget.get().checked_sub(count)?);
        Some(())
    }

    fn bind(&mut self, name: &'p str, binding: Binding<'p, 'a>) {
        self.names.insert(name, binding);
        self.changes.remove(name);
    }

    fn declare(&mut self, statements: &'p [Statement<'a>], depth: usize) {
        for statement in statements {
            self.declare_statement(statement, depth);
        }
    }

    fn declare_variables(&mut self, declaration: &'p VariableDeclaration<'a>, depth: usize) {
        for declarator in &declaration.declarations {
            let value = declarator.init.as_ref();
            if let Some(name) = declarator.id.get_identifier_name() {
                let binding = value.map_or(Binding::Unknown, Binding::Value);
                self.bind(name.as_str(), binding);
            } else if self.limits.variant.is_some() {
                let value = value.and_then(|value| self.evaluate(value, depth));
                self.bind_pattern(&declarator.id, value);
            }
        }
    }

    fn declare_function(&mut self, function: &'p Function<'a>) {
        if let Some(id) = &function.id {
            self.bind(id.name.as_str(), Binding::Function(function));
        }
    }

    /// Binds the names in a pattern such as `{ a, b: [c] }` to parts of the value.
    fn bind_pattern(&mut self, pattern: &'p BindingPattern<'a>, value: Option<Value>) {
        let value = value.filter(|value| !value.is_null());
        match pattern {
            BindingPattern::BindingIdentifier(name) => {
                let binding =
                    value.map_or(Binding::Unknown, |value| Binding::Constant(Rc::new(value)));
                self.bind(name.name.as_str(), binding);
            }
            BindingPattern::AssignmentPattern(pattern) => {
                match (value, pattern.left.get_identifier_name()) {
                    (None, Some(name)) => {
                        self.bind(name.as_str(), Binding::Value(&pattern.right));
                    }
                    (value, _) => self.bind_pattern(&pattern.left, value),
                }
            }
            BindingPattern::ObjectPattern(pattern) => {
                for property in &pattern.properties {
                    let key = property.key.static_name();
                    let key = key.as_ref().and_then(|key| key.as_str());
                    let part = key.and_then(|key| value.as_ref()?.get(key).cloned());
                    self.bind_pattern(&property.value, part);
                }
            }
            BindingPattern::ArrayPattern(pattern) => {
                for (index, element) in pattern.elements.iter().enumerate() {
                    if let Some(element) = element {
                        let part = value.as_ref().and_then(|value| value.get(index).cloned());
                        self.bind_pattern(element, part);
                    }
                }
            }
        }
    }

    fn declare_statement(&mut self, statement: &'p Statement<'a>, depth: usize) {
        match statement {
            Statement::VariableDeclaration(declaration) => {
                self.declare_variables(declaration, depth);
            }
            Statement::FunctionDeclaration(function) => self.declare_function(function),
            Statement::ExportDeclaration(export) => match &export.declaration {
                Declaration::VariableDeclaration(declaration) => {
                    self.declare_variables(declaration, depth);
                }
                Declaration::FunctionDeclaration(function) => {
                    self.declare_function(function);
                }
                _ => {}
            },
            Statement::ImportDeclaration(import) => {
                let Some(source) = import.source.value.as_str() else {
                    return;
                };
                for specifier in import.specifiers.iter().flatten() {
                    let exported = match specifier {
                        ImportDeclarationSpecifier::ImportDefaultSpecifier(_) => "default",
                        ImportDeclarationSpecifier::ImportSpecifier(specifier)
                            if self.limits.find_module.is_some() =>
                        {
                            match &specifier.imported {
                                ModuleExportName::IdentifierName(name) => name.name.as_str(),
                                _ => continue,
                            }
                        }
                        _ => continue,
                    };
                    let name = specifier.local().name.as_str();
                    self.bind(name, Binding::Import(source, exported));
                }
            }
            Statement::ExpressionStatement(statement) => self.add_change(&statement.expression),
            Statement::BlockStatement(block) => self.declare(&block.body, depth),
            Statement::IfStatement(statement) => {
                self.declare_statement(&statement.consequent, depth);
                if let Some(alternate) = &statement.alternate {
                    self.declare_statement(alternate, depth);
                }
            }
            _ => {}
        }
    }

    /// Handles `a.b = c`, `a.b.push(c)` and `a.b.unshift(c)`.
    fn add_change(&mut self, expression: &'p Expression<'a>) {
        let (target, kind) = match expression {
            Expression::AssignmentExpression(assignment) => {
                let target = match &assignment.left {
                    AssignmentTarget::StaticMemberExpression(target) => member_path(target),
                    AssignmentTarget::ComputedMemberExpression(target) => computed_path(target),
                    _ => return,
                };
                (target, ChangeKind::Assign(&assignment.right))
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
                            self.returned_by(function, &self.given(), MAX_DEPTH)
                        }
                        declaration => declaration
                            .as_expression()
                            .and_then(|expression| self.evaluate(expression, MAX_DEPTH)),
                    };
                }
                Statement::ExportNamedDeclaration(_) | Statement::ExportFromDeclaration(_)
                    if self.limits.variant.is_some() =>
                {
                    exports = self.named_export(statement, "default").or(exports);
                }
                Statement::ExpressionStatement(statement) => {
                    self.assign_exports(&statement.expression, &mut exports);
                }
                _ => {}
            }
        }
        exports
    }

    /// The value of the export with this name, if the statement has that.
    fn named_export(&self, statement: &'p Statement<'a>, name: &str) -> Option<Value> {
        let find = |specifiers: &'p [ExportSpecifier<'a>]| {
            let mut specifiers = specifiers.iter();
            let found = specifiers.find(|specifier| specifier.exported.name() == name)?;
            Some(found.local.name())
        };
        match statement {
            Statement::ExportDeclaration(export) => {
                let is_wanted = match &export.declaration {
                    Declaration::VariableDeclaration(declaration) => {
                        let names = declaration.declarations.iter();
                        let mut names = names.filter_map(|item| item.id.get_identifier_name());
                        names.any(|id| id == name)
                    }
                    Declaration::FunctionDeclaration(function) => {
                        function.id.as_ref().is_some_and(|id| id.name == name)
                    }
                    _ => false,
                };
                is_wanted.then(|| self.variable(name, MAX_DEPTH))?
            }
            Statement::ExportNamedDeclaration(export) => {
                self.variable(find(&export.specifiers)?.as_str(), MAX_DEPTH)
            }
            Statement::ExportFromDeclaration(export) => {
                let local = find(&export.specifiers)?;
                self.load(export.source.value.as_str()?, local.as_str())
            }
            _ => None,
        }
    }

    /// The value of the export with this name, or else that property of the default
    /// export, which is what CommonJS has.
    fn export(&self, program: &'p Program<'a>, name: &str) -> Option<Value> {
        if name == "default" {
            return self.exports(program);
        }
        let mut statements = program.body.iter();
        let found = statements.find_map(|statement| self.named_export(statement, name));
        found.or_else(|| self.exports(program)?.get(name).cloned())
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
                Item::Spread(argument) => match self.evaluate(argument, depth) {
                    Some(Value::Array(spread)) => values.extend(spread),
                    // Tells that there is more.
                    _ if self.limits.variant.is_some() => values.push(Value::Null),
                    _ => {}
                },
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
            Expression::TemplateLiteral(template) => {
                let mut text = String::new();
                for (index, quasi) in template.quasis.iter().enumerate() {
                    text.push_str(quasi.value.cooked.as_ref()?.as_str()?);
                    if let Some(part) = template.expressions.get(index) {
                        text.push_str(&to_piece(&self.evaluate(part, depth)?)?);
                    }
                }
                Some(text.into())
            }
            Expression::BinaryExpression(binary) if binary.operator == BinaryOperator::Addition => {
                let left = self.evaluate(&binary.left, depth)?;
                let right = self.evaluate(&binary.right, depth)?;
                Some(format!("{}{}", left.as_str()?, right.as_str()?).into())
            }
            Expression::BooleanLiteral(literal) => Some(literal.value.into()),
            Expression::NumericLiteral(literal) => Some(literal.value.into()),
            Expression::NullLiteral(_) => Some(Value::Null),
            Expression::RegExpLiteral(literal) => {
                let pattern = literal.regex.pattern.text.to_string();
                Some(json!({ REGEX: pattern }))
            }
            Expression::Identifier(identifier) => self.variable(identifier.name.as_str(), depth),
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
                            let unknown = self.limits.variant.map(|_| Value::Null);
                            if let (Some(key), Some(value)) = (key, value.or(unknown)) {
                                map.insert(key, value);
                            }
                        }
                    }
                }
                Some(Value::Object(map))
            }
            // Either side may be used, so prefer the one that is known.
            Expression::ConditionalExpression(_) => {
                let mut sides = Vec::new();
                let mut rest = expression;
                while let Expression::ConditionalExpression(conditional) = rest {
                    sides.push(&conditional.consequent);
                    rest = &conditional.alternate;
                }
                sides.push(rest);
                let mut order = self.limits.choose(sides.len());
                order.find_map(|index| self.evaluate(sides[index], depth))
            }
            Expression::LogicalExpression(logical) => {
                let sides = [&logical.right, &logical.left];
                let find = |index: usize| self.evaluate(sides[index], depth);
                match logical.operator {
                    LogicalOperator::And => find(0).or_else(|| find(1)),
                    _ => self.limits.choose(2).find_map(find),
                }
            }
            Expression::TSNonNullExpression(expression) => {
                self.evaluate(&expression.expression, depth)
            }
            Expression::TSAsExpression(expression) => self.evaluate(&expression.expression, depth),
            Expression::TSSatisfiesExpression(expression) => {
                self.evaluate(&expression.expression, depth)
            }
            Expression::ParenthesizedExpression(expression) => {
                self.evaluate(&expression.expression, depth)
            }
            Expression::AwaitExpression(expression) => self.evaluate(&expression.argument, depth),
            Expression::ArrowFunctionExpression(function) => {
                self.arrow(function, &self.given(), depth)
            }
            Expression::FunctionExpression(function) => {
                self.returned_by(function, &self.given(), depth)
            }
            Expression::CallExpression(call) => self.call(call, depth),
            Expression::NewExpression(new) if new.callee.is_specific_id("URL") => {
                let cwd = self.limits.variant?.place.cwd;
                let arguments = self.arguments(&new.arguments, depth);
                let [Some(Value::String(path)), Some(Value::String(base))] = arguments.as_slice()
                else {
                    return None;
                };
                Some(join(&join(cwd, dirname(base)), path).into())
            }
            // An object with the arguments, by the name of the class.
            Expression::NewExpression(new) => {
                self.limits.variant?;
                let name = match &new.callee {
                    Expression::Identifier(name) => name.name.as_str(),
                    Expression::StaticMemberExpression(member) => member.property.name.as_str(),
                    _ => return None,
                };
                let options = self.arguments(&new.arguments, depth).into_iter().next();
                Some(json!({ name: options.flatten() }))
            }
            Expression::StaticMemberExpression(member) => {
                let name = member.property.name.as_str();
                if matches!(&member.object, Expression::ImportMeta(_)) {
                    self.limits.variant?;
                    let path = to_text(self.path);
                    return match name {
                        "url" | "filename" => Some(path.into()),
                        "dirname" | "dir" => Some(dirname(&path).into()),
                        _ => None,
                    };
                }
                match self.evaluate(&member.object, depth)? {
                    // Those of a URL.
                    path @ Value::String(_) if matches!(name, "href" | "pathname") => Some(path),
                    value => value.get(name).cloned(),
                }
            }
            Expression::ComputedMemberExpression(member) if self.limits.variant.is_some() => {
                let object = self.evaluate(&member.object, depth)?;
                match self.evaluate(&member.expression, depth) {
                    Some(Value::String(key)) => object.get(key).cloned(),
                    Some(Value::Number(index)) => object.get(index.as_f64()? as usize).cloned(),
                    Some(_) => None,
                    // It can be any of them.
                    None => {
                        let values: Vec<&Value> = object.as_object()?.values().collect();
                        let index = self.limits.choose(values.len()).next()?;
                        Some(values[index].clone())
                    }
                }
            }
            _ => None,
        }
    }

    fn variable(&self, name: &str, depth: usize) -> Option<Value> {
        let value = match self.names.get(name) {
            Some(Binding::Value(value)) => self.evaluate(value, depth),
            Some(Binding::Function(function)) => self.returned_by(function, &[], depth),
            Some(Binding::Import(source, name)) => self.load(source, name),
            Some(Binding::Constant(value)) => Some(value.as_ref().clone()),
            Some(Binding::Unknown) => None,
            None => {
                self.limits.variant?;
                let path = to_text(self.path);
                match name {
                    "__filename" => Some(path.into()),
                    "__dirname" => Some(dirname(&path).into()),
                    _ => None,
                }
            }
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
                    // What becomes something else than an object isn't understood.
                    let new = self.evaluate(new, depth);
                    let new = new.filter(|new| new.is_object() || !target.is_object());
                    if let Some(new) = new {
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
                return self.load(source.as_str()?, "default");
            }
            Expression::StaticMemberExpression(callee) => {
                let is_object = |name: &str| matches!(&callee.object, Expression::Identifier(object) if object.name == name);
                match callee.property.name.as_str() {
                    // A path into the package.
                    "resolve"
                        if is_object("require")
                            || matches!(callee.object, Expression::ImportMeta(_)) =>
                    {
                        let name = arguments().into_iter().next()?;
                        return Some(self.installed(&name).map_or(name, Value::from));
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
        if let Some(variant) = self.limits.variant {
            let value = self.known_call(call, variant.place.cwd, depth);
            if value.is_some() {
                return value;
            }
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

    /// Handles functions of the file, and some that configurations often use.
    fn known_call(&self, call: &'p CallExpression<'a>, cwd: &str, depth: usize) -> Option<Value> {
        let arguments = self.arguments(&call.arguments, depth);
        let (object, name) = match &call.callee {
            Expression::Identifier(callee) => (None, callee.name.as_str()),
            Expression::StaticMemberExpression(callee) => {
                (Some(&callee.object), callee.property.name.as_str())
            }
            _ => return None,
        };
        let is_object = |name: &str| object.is_some_and(|object| object.is_specific_id(name));
        // Functions of the project that combine configurations change them, so for
        // those it's better to combine all of them, as with the ones of packages.
        let objects = arguments.iter().flatten().filter(|value| value.is_object());
        if object.is_none() && objects.count() < 2 {
            let value = match self.names.get(name) {
                Some(Binding::Import(source, name)) => self.load(source, name),
                Some(_) => self.apply(&call.callee, &arguments, depth),
                None => None,
            };
            if value.is_some() {
                return value;
            }
        }
        if is_object("process") && name == "cwd" {
            return Some(cwd.into());
        }
        if is_object("Promise") {
            return None;
        }
        if is_object("Object") {
            let first = arguments.first()?.as_ref()?;
            return match name {
                "keys" => Some(first.as_object()?.keys().cloned().collect()),
                "values" => Some(first.as_object()?.values().cloned().collect()),
                "entries" => {
                    let entries = first.as_object()?.iter();
                    Some(entries.map(|(key, value)| json!([key, value])).collect())
                }
                "fromEntries" => {
                    let entries = first.as_array()?.iter();
                    let entries = entries
                        .filter_map(|entry| Some((entry.get(0)?.as_str()?, entry.get(1)?.clone())));
                    Some(
                        entries
                            .map(|(key, value)| (key.to_string(), value))
                            .collect(),
                    )
                }
                _ => None,
            };
        }
        let texts = arguments.iter().map(|argument| argument.as_ref()?.as_str());
        let texts: Option<Vec<&str>> = texts.collect();
        if let Some(Value::Array(items)) = object.and_then(|object| self.evaluate(object, depth)) {
            let function = call.arguments.first().and_then(Argument::as_expression);
            return match name {
                "map" | "flatMap" => {
                    let function = function?;
                    let items = items.into_iter();
                    let items = items.filter_map(|item| self.apply(function, &[Some(item)], depth));
                    Some(match name {
                        "map" => items.collect(),
                        _ => flatten(items),
                    })
                }
                "flat" => Some(flatten(items.into_iter())),
                "join" => {
                    let items: Option<Vec<String>> = items.iter().map(to_piece).collect();
                    Some(items?.join(texts?.first().unwrap_or(&",")).into())
                }
                _ => None,
            };
        }
        let paths = texts.filter(|paths| !paths.is_empty())?;
        match name {
            "resolve" => {
                let path = paths
                    .iter()
                    .fold(cwd.to_string(), |dir, path| join(&dir, path));
                Some(path.into())
            }
            "join" => Some(join("", &paths.join("/")).into()),
            "dirname" => Some(dirname(paths[0]).into()),
            "fileURLToPath" | "pathToFileURL" | "normalizePath" => Some(paths[0].into()),
            _ => None,
        }
    }

    /// The arguments of a call by their position.
    fn arguments(&self, arguments: &'p [Argument<'a>], depth: usize) -> Vec<Option<Value>> {
        let arguments = arguments.iter().map(Argument::as_expression);
        arguments
            .map(|argument| self.evaluate(argument?, depth))
            .collect()
    }

    /// What a function returns for these arguments.
    fn apply(
        &self,
        function: &'p Expression<'a>,
        arguments: &[Option<Value>],
        depth: usize,
    ) -> Option<Value> {
        let depth = depth.checked_sub(1)?;
        match function {
            Expression::ArrowFunctionExpression(function) => self.arrow(function, arguments, depth),
            Expression::FunctionExpression(function) => {
                self.returned_by(function, arguments, depth)
            }
            Expression::Identifier(name) => match self.names.get(name.name.as_str())? {
                Binding::Value(value) => self.apply(value, arguments, depth),
                Binding::Function(function) => self.returned_by(function, arguments, depth),
                _ => None,
            },
            // `require("./a")` gives what the function returns.
            Expression::CallExpression(call) if call.callee.is_specific_id("require") => {
                self.call(call, depth)
            }
            _ => None,
        }
    }

    /// The arguments for a function that is the value of something.
    fn given(&self) -> Vec<Option<Value>> {
        let variant = self.limits.variant.as_ref();
        let argument = variant.and_then(|variant| variant.place.argument);
        argument.map(|text| Some(text.into())).into_iter().collect()
    }

    fn arrow(
        &self,
        function: &'p ArrowFunctionExpression<'a>,
        arguments: &[Option<Value>],
        depth: usize,
    ) -> Option<Value> {
        match &function.body {
            ArrowFunctionBody::FunctionBody(body) => {
                self.returned(&function.params, body, arguments, depth)
            }
            body => self
                .enter(&function.params, &[], arguments, depth)?
                .evaluate(body.as_expression()?, depth),
        }
    }

    /// The directory of a package, for a file that a configuration imports. That
    /// can be in another package of the project, which has its own dependencies.
    fn installed(&self, name: &Value) -> Option<String> {
        let name = name.as_str()?;
        if self.limits.files == MAX_DEPTH_OF_FILES || name.starts_with(['.', '/']) {
            return None;
        }
        self.limits.variant?;
        let dirs = self.path.ancestors().skip(1);
        let mut paths = dirs.map(|dir| dir.join("node_modules").join(name));
        Some(to_text(&paths.find(|path| path.exists())?))
    }

    /// The file that an import leads to.
    fn find_file(&self, source: &str) -> Option<PathBuf> {
        let key = (self.path.to_path_buf(), source.to_string());
        let mut paths = self.limits.loaded.paths.borrow_mut();
        let path = paths
            .entry(key)
            .or_insert_with(|| self.look_for_file(source));
        path.clone()
    }

    fn look_for_file(&self, source: &str) -> Option<PathBuf> {
        if !source.starts_with('.') {
            return self.limits.find_module?(source);
        }
        let path = self.path.parent()?.join(source);
        resolve_module(&path).or_else(|| {
            // TypeScript imports `a.ts` as `a.js`.
            let extension = path.extension()?.to_str()?.replace("js", "ts");
            Some(path.with_extension(extension)).filter(|path| path.is_file())
        })
    }

    /// Reads an export of another file of the project.
    fn load(&self, source: &str, name: &str) -> Option<Value> {
        let path = self.find_file(source)?;
        let limits = Limits {
            files: self.limits.files.checked_sub(1)?,
            ..self.limits
        };
        let key = (path, name.to_string());
        let loaded = &limits.loaded.exports;
        if let Some(value) = loaded.borrow().get(&key) {
            return value.clone();
        }
        if loaded.borrow().len() >= MAX_EXPORTS {
            return None;
        }
        // Files can import each other.
        loaded.borrow_mut().insert(key.clone(), None);
        let (path, _) = &key;
        let text = fs::read_to_string(path).ok()?;
        let value = match name {
            "default" => parse_config_at(path, &text, limits),
            name => parse_export(path, &text, name, limits),
        };
        loaded.borrow_mut().insert(key, value.clone());
        value
    }

    fn returned_by(
        &self,
        function: &'p Function<'a>,
        arguments: &[Option<Value>],
        depth: usize,
    ) -> Option<Value> {
        let body = function.body.as_ref()?;
        self.returned(&function.params, body, arguments, depth)
    }

    /// The scope of a function.
    fn enter(
        &self,
        params: &'p FormalParameters<'a>,
        body: &'p [Statement<'a>],
        arguments: &[Option<Value>],
        depth: usize,
    ) -> Option<Self> {
        self.take_steps(self.names.len())?;
        let mut scope = self.clone();
        for (index, param) in params.items.iter().enumerate() {
            let value = arguments.get(index).cloned().flatten();
            scope.bind_pattern(&param.pattern, value);
        }
        scope.declare(body, depth);
        Some(scope)
    }

    /// What a function returns at its end, or else passes to `config.set`. One
    /// that has neither can change what it gets.
    fn returned(
        &self,
        params: &'p FormalParameters<'a>,
        body: &'p FunctionBody<'a>,
        arguments: &[Option<Value>],
        depth: usize,
    ) -> Option<Value> {
        let scope = self.enter(params, &body.statements, arguments, depth)?;
        let mut returned = Vec::new();
        find_returned(
            &body.statements,
            self.limits.variant.is_some(),
            &mut returned,
        );
        if returned.is_empty() && self.limits.variant.is_some() {
            let param = params.items.first()?.pattern.get_identifier_name()?;
            let is_changed = scope.changes.contains_key(param.as_str());
            return is_changed.then(|| scope.variable(param.as_str(), depth))?;
        }
        returned.reverse();
        let mut order = self.limits.choose(returned.len());
        order.find_map(|index| scope.evaluate(returned[index], depth))
    }
}

/// Finds what the statements return or pass to `config.set`. `is_deep` includes
/// the statements in others.
fn find_returned<'p, 'a>(
    statements: &'p [Statement<'a>],
    is_deep: bool,
    found: &mut Vec<&'p Expression<'a>>,
) {
    for statement in statements {
        match statement {
            Statement::ReturnStatement(statement) => found.extend(&statement.argument),
            Statement::ExpressionStatement(statement) => {
                let Expression::CallExpression(call) = &statement.expression else {
                    continue;
                };
                let Expression::StaticMemberExpression(callee) = &call.callee else {
                    continue;
                };
                if callee.property.name == "set" {
                    found.extend(call.arguments.first().and_then(Argument::as_expression));
                }
            }
            Statement::BlockStatement(block) if is_deep => {
                find_returned(&block.body, is_deep, found);
            }
            Statement::IfStatement(statement) if is_deep => {
                let sides = [Some(&statement.consequent), statement.alternate.as_ref()];
                for side in sides.into_iter().flatten() {
                    find_returned(std::slice::from_ref(side), is_deep, found);
                }
            }
            Statement::SwitchStatement(statement) if is_deep => {
                for case in &statement.cases {
                    find_returned(&case.consequent, is_deep, found);
                }
            }
            Statement::TryStatement(statement) if is_deep => {
                find_returned(&statement.block.body, is_deep, found);
            }
            _ => {}
        }
    }
}

/// A piece of a text.
fn to_piece(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.as_f64()?.to_string()),
        _ => None,
    }
}

/// Replaces lists by their items.
fn flatten(items: impl Iterator<Item = Value>) -> Value {
    let items = items.flat_map(|item| match item {
        Value::Array(items) => items,
        item => vec![item],
    });
    items.collect()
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
    let (name, mut path) = object_path(&member.object)?;
    path.push(member.property.name.as_str());
    Some((name, path))
}

/// The same for `a.b["c"]`.
fn computed_path<'p>(member: &'p ComputedMemberExpression) -> Option<(&'p str, Vec<&'p str>)> {
    let Expression::StringLiteral(key) = &member.expression else {
        return None;
    };
    let (name, mut path) = object_path(&member.object)?;
    path.push(key.value.as_str()?);
    Some((name, path))
}

fn object_path<'p>(object: &'p Expression) -> Option<(&'p str, Vec<&'p str>)> {
    match object {
        Expression::Identifier(object) => Some((object.name.as_str(), Vec::new())),
        Expression::StaticMemberExpression(object) => member_path(object),
        Expression::ComputedMemberExpression(object) => computed_path(object),
        _ => None,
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
    use super::*;

    fn place(cwd: &str) -> Place<'_> {
        Place {
            cwd,
            find_module: &|_| None,
            argument: None,
        }
    }

    fn parse(source: &str) -> Option<Value> {
        parse_module(Path::new("a.js"), source)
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

    #[test]
    fn reads_files_once() {
        let dir = std::env::temp_dir().join(format!("depclean-value-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        // Without that, each file doubles the time.
        for index in 0..8 {
            let next = index + 1;
            let uses = "a, ".repeat(20);
            let source =
                format!("import a from './{next}.js'; export default [{uses}].length ? a : [a]");
            fs::write(dir.join(format!("{index}.js")), source).unwrap();
        }
        fs::write(dir.join("8.js"), "export default 'b'").unwrap();
        let path = dir.join("0.js");
        let source = fs::read_to_string(&path).unwrap();
        let start = std::time::Instant::now();
        let found = parse_variants(&path, &source, place("/"));
        fs::remove_dir_all(&dir).unwrap();
        assert!(!found.is_empty());
        assert!(start.elapsed().as_secs() < 5);
    }

    #[test]
    fn yaml_documents() {
        let source = "# A\n---\na: |\n  --- b\n--- # B\n- c\n";
        let expected = [json!({ "a": "--- b\n" }), json!(["c"])];
        assert_eq!(parse_yaml_documents(source), expected);
    }

    #[test]
    fn paths_and_variants() {
        let source = "module.exports = {
            [path.join(__dirname, '../b')]: `${join('c', 'd')}/e`,
            f: g ? 'h' : resolve('i'),
            j: k(),
        }";
        let found = parse_variants(Path::new("/a/a.js"), source, place("/l"));
        let expected = ["h", "/l/i"].map(|f| json!({ "/b": "c/d/e", "f": f, "j": null }));
        assert_eq!(found, expected);
    }

    #[test]
    fn variants() {
        let cases = [
            (
                "export default ({ mode }) => mode === 'a' ? { b: 'x' } : { c: 'y' }",
                vec![json!({ "b": "x" }), json!({ "c": "y" })],
            ),
            (
                "module.exports = () => { if (a) return { b: 'x' }; return { c: 'y' } }",
                vec![json!({ "b": "x" }), json!({ "c": "y" })],
            ),
            (
                "export default { a: resolve('b'), c: new URL('./d', import.meta.url), e }",
                vec![json!({ "a": "/p/b", "c": "/p/x/d", "e": null })],
            ),
            (
                "const a = (b, c) => ({ [b]: c }); export default { ...a('d', 'e') }",
                vec![json!({ "d": "e" })],
            ),
            (
                "function mix(a, b) { a.c = b.c; return a } module.exports = mix({ d: ['1'] }, { c: 'y', d: ['3'] })",
                vec![json!({ "c": "y", "d": ["1", "3"] })],
            ),
            (
                "export default { a: [...b, 'c'] }",
                vec![json!({ "a": [null, "c"] })],
            ),
            (
                "module.exports = { a: (b) => { b.c['d/e'] = 'f'; b.g.push('h') }, i: (j) => {} }",
                vec![json!({ "a": { "c": { "d/e": "f" }, "g": ["h"] }, "i": null })],
            ),
            (
                "module.exports = { a: [new b.ProvidePlugin({ c: 'd' })] }",
                vec![json!({ "a": [{ "ProvidePlugin": { "c": "d" } }] })],
            ),
        ];
        for (source, expected) in cases {
            let mut found = parse_variants(Path::new("/p/x/a.js"), source, place("/p"));
            found.sort_by_key(Value::to_string);
            assert_eq!(found, expected, "{source}");
        }
    }
}
