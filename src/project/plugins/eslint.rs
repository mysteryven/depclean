//! See https://eslint.org/docs/latest/use/configure/configuration-files.

use std::collections::HashSet;

use oxc_ast::ast::*;
use oxc_ast_visit::{walk, Visit};
use serde_json::{json, Value};

use super::{
    ast::{
        find_object, find_property, is_imported_as, key_of, properties, string_value, string_values,
    },
    babel, is_internal, major, ConfigFile, FromProgram, Input, Plugin,
};
use crate::{
    project::resolve::installed_name,
    value::{self, strings},
};

pub const PLUGIN: Plugin = Plugin {
    name: "eslint",
    enablers: &["eslint", "@eslint/js"],
    is_enabled: Some(|project| {
        let name = project.manifest.get("name").and_then(Value::as_str);
        name.is_some_and(|name| {
            name.starts_with("eslint-config") || name.contains("/eslint-config")
        })
    }),
    manifest_key: Some("eslintConfig"),
    config: &[
        "eslint.config.{js,cjs,mjs,ts,cts,mts}",
        ".eslintrc",
        ".eslintrc.{js,json,cjs}",
        ".eslintrc.{yml,yaml}",
        "package.json",
    ],
    resolve_config: Some(|config, _| find_dependencies(config)),
    needs_config: |file| {
        let is_next = file.project.is_listed("eslint-config-next");
        !is_flat(file) && !(is_next && major(file.project.manifest, "eslint") == Some(9))
    },
    resolve_program: Some(resolve_program),
    ..super::PLUGIN
};

/// Whether it has the format of ESLint 9, going by the name.
fn is_flat(file: &ConfigFile) -> bool {
    file.name().contains("eslint.config")
}

/// Finds what settings such as `import/resolver` name.
pub fn find_resolvers(settings: Option<&Value>) -> Vec<Input> {
    let settings = settings.and_then(Value::as_object).into_iter().flatten();
    let settings = settings.filter_map(|(key, setting)| {
        let kind = ImportSetting::new(key)?;
        Some((kind, resolvers(setting)))
    });
    let inputs = settings.flat_map(|(kind, names)| {
        let inputs = names
            .into_iter()
            .filter_map(move |name| kind.resolve(&name));
        inputs.collect::<Vec<_>>()
    });
    inputs.collect()
}

/// Finds what a configuration in the format up to ESLint 8 uses.
pub fn find_dependencies(config: &Value) -> Vec<Input> {
    let mut inputs = Vec::new();
    let mut packages = Vec::new();
    for name in strings(config.get("extends")) {
        if is_internal(name) {
            inputs.push(Input::config("eslint", name));
            continue;
        }
        let kind = match name.starts_with("plugin:") {
            true => "eslint-plugin",
            false => "eslint-config",
        };
        packages.push(resolve_name(name, kind));
    }
    // Its recommended configuration extends the other.
    if packages
        .iter()
        .any(|name| name.starts_with("eslint-plugin-prettier"))
    {
        packages.push("eslint-config-prettier".to_string());
    }
    inputs.extend(packages.iter().map(|name| Input::config("eslint", name)));
    let plugins = strings(config.get("plugins")).into_iter();
    packages.extend(plugins.map(|name| resolve_name(name, "eslint-plugin")));
    inputs.extend(packages.into_iter().map(Input::package));

    let options = config.get("parserOptions");
    let parsers = [Some(config), options].into_iter().flatten();
    for parser in parsers.filter_map(|config| config.get("parser")) {
        match parser {
            Value::String(name) => inputs.push(to_parser(name)),
            Value::Object(parsers) => {
                inputs.extend(parsers.values().filter_map(Value::as_str).map(to_parser));
            }
            _ => {}
        }
    }
    if let Some(options) = options.and_then(|options| options.get("babelOptions")) {
        inputs.extend(babel::find_dependencies(options, false));
    }
    inputs.extend(find_resolvers(config.get("settings")));
    match config.get("overrides") {
        Some(Value::Array(overrides)) => {
            inputs.extend(overrides.iter().flat_map(find_dependencies));
        }
        Some(overrides) => inputs.extend(find_dependencies(overrides)),
        None => {}
    }
    inputs
}

fn to_parser(name: impl AsRef<str>) -> Input {
    let name = name.as_ref();
    Input::module(name).optional(name == "espree")
}

/// The package for the short name of a plugin or a configuration.
fn resolve_name(raw: &str, kind: &str) -> String {
    let (name, is_plugin) = match raw.strip_prefix("plugin:") {
        Some(name) => (name, true),
        None => (raw.split(':').next().unwrap_or(raw), false),
    };
    if is_full_name(name) {
        return name.to_string();
    }
    let mut parts = name.splitn(3, '/');
    let (first, second, rest) = (parts.next().unwrap_or(name), parts.next(), parts.next());
    if !first.starts_with('@') {
        return format!("{kind}-{first}");
    }
    let rest = rest.map(|rest| format!("/{rest}"));
    match second.filter(|name| !name.is_empty()) {
        // As in `plugin:@a/recommended`.
        _ if is_plugin && rest.is_none() => format!("{first}/{kind}"),
        Some(id) => format!("{first}/{kind}-{id}{}", rest.unwrap_or_default()),
        None => format!("{first}/{kind}"),
    }
}

fn is_full_name(name: &str) -> bool {
    name == "eslint"
        || ["eslint-config", "eslint-plugin"].iter().any(|kind| {
            name.ends_with(&format!("/{kind}"))
                || name.contains(&format!("{kind}-"))
                || name
                    .find(&format!("{kind}/"))
                    .is_some_and(|start| start > 0)
        })
}

/// The settings of `eslint-plugin-import` that name packages.
#[derive(Clone, Copy, PartialEq)]
enum ImportSetting {
    Resolver,
    Parsers,
}

impl ImportSetting {
    fn new(key: &str) -> Option<Self> {
        match key {
            "import/resolver" | "import-x/resolver" | "import-x/resolver-legacy" => {
                Some(Self::Resolver)
            }
            "import/parsers" | "import-x/parsers" => Some(Self::Parsers),
            _ => None,
        }
    }

    fn resolve(self, name: &str) -> Option<Input> {
        Some(Input::module(match self {
            Self::Resolver if name == "node" => return None,
            Self::Resolver if is_internal(name) => name.to_string(),
            _ if name.starts_with('/') => installed_name(name),
            Self::Resolver => format!("eslint-import-resolver-{name}"),
            Self::Parsers => name.to_string(),
        }))
    }
}

/// The names in a string, a list, or the keys of an object.
fn resolvers(setting: &Value) -> Vec<String> {
    match setting {
        Value::String(name) => vec![name.clone()],
        Value::Array(items) => items.iter().flat_map(resolvers).collect(),
        Value::Object(map) if map.contains_key("name") && map.contains_key("resolver") => {
            Vec::new()
        }
        Value::Object(map) => map.keys().cloned().collect(),
        _ => Vec::new(),
    }
}

/// A flat configuration imports what it uses, except for a few settings.
fn resolve_program(program: &Program, file: &ConfigFile) -> FromProgram {
    match is_flat(file) || exports_flat(program) {
        true => FromProgram::complete(find_in_flat(program, file)),
        false => FromProgram {
            inputs: Vec::new(),
            is_complete: false,
        },
    }
}

pub fn find_in_flat(program: &Program, file: &ConfigFile) -> Vec<Input> {
    let mut finder = Finder {
        program,
        file,
        compats: HashSet::new(),
        inputs: Vec::new(),
    };
    finder.visit_program(program);
    let mut inputs = finder.inputs;
    inputs.push(Input::package("eslint-import-resolver-typescript").optional(true));
    inputs
}

/// Whether the default export is a list or a call, which isn't possible in the
/// format before.
fn exports_flat(program: &Program) -> bool {
    let mut statements = program.body.iter();
    statements.any(|statement| {
        let Statement::ExportDefaultDeclaration(export) = statement else {
            return false;
        };
        let expression = export.declaration.as_expression();
        expression.is_some_and(|expression| {
            matches!(
                expression.get_inner_expression(),
                Expression::ArrayExpression(_) | Expression::CallExpression(_)
            )
        })
    })
}

struct Finder<'f, 'a> {
    program: &'f Program<'a>,
    file: &'f ConfigFile<'f>,
    /// The variables with a `new FlatCompat()`.
    compats: HashSet<String>,
    inputs: Vec<Input>,
}

impl Finder<'_, '_> {
    fn add_resolvers(&mut self, kind: ImportSetting, setting: &Expression) {
        let mut add = |name: &str| {
            let is_skipped = name.is_empty() || name == "node" || is_internal(name);
            let input = kind.resolve(name).filter(|_| !is_skipped);
            self.inputs.extend(input.map(|input| input.optional(true)));
        };
        match setting {
            Expression::ArrayExpression(array) => {
                let items = array.elements.iter();
                for item in items.filter_map(ArrayExpressionElement::as_expression) {
                    self.add_resolvers(kind, item);
                }
            }
            Expression::ObjectExpression(object) => {
                let has = |name| find_property(object, name).is_some();
                if kind == ImportSetting::Resolver && has("name") && has("resolver") {
                    return;
                }
                properties(object)
                    .filter_map(key_of)
                    .for_each(|name| add(&name));
            }
            setting => string_value(setting).into_iter().for_each(add),
        }
    }
}

impl<'a> Visit<'a> for Finder<'_, 'a> {
    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        if let Some(Expression::NewExpression(new)) = &declarator.init {
            let class = new.callee.get_identifier_reference();
            let is_compat = class.is_some_and(|class| {
                is_imported_as(self.program, "@eslint/eslintrc", "FlatCompat", &class.name)
            });
            if let Some(name) = declarator.id.get_identifier_name().filter(|_| is_compat) {
                self.compats.insert(name.to_string());
            }
        }
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Expression::StaticMemberExpression(callee) = &call.callee {
            let object = callee.object.get_identifier_reference();
            let is_compat =
                object.is_some_and(|object| self.compats.contains(object.name.as_str()));
            let arguments = call.arguments.iter().filter_map(Argument::as_expression);
            let config = match callee.property.name.as_str() {
                method @ ("extends" | "plugins") if is_compat => {
                    let names: Vec<&str> = arguments.filter_map(string_value).collect();
                    json!({ method: names })
                }
                "config" if is_compat => {
                    let path = std::path::Path::new(self.file.path);
                    let mut values =
                        arguments.filter_map(|config| value::evaluate(self.program, path, config));
                    values.next().unwrap_or_default()
                }
                _ => Value::Null,
            };
            self.inputs.extend(find_dependencies(&config));
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_object_expression(&mut self, object: &ObjectExpression<'a>) {
        for setting in find_object(object, "settings")
            .into_iter()
            .flat_map(properties)
        {
            let kind = key_of(setting).and_then(|key| ImportSetting::new(&key));
            if let Some(kind) = kind {
                self.add_resolvers(kind, &setting.value);
            }
        }
        if let Some(options) = find_object(object, "babelOptions") {
            let list = |key| string_values(find_property(options, key));
            let config = json!({ "plugins": list("plugins"), "presets": list("presets") });
            self.inputs.extend(babel::find_dependencies(&config, false));
        }
        let parser = find_object(object, "parserOptions");
        match parser.and_then(|options| find_property(options, "parser")) {
            Some(Expression::ObjectExpression(parsers)) => {
                // It can be the parser itself.
                let is_parser = parsers.properties.len() != properties(parsers).count()
                    || ["parse", "parseForESLint"]
                        .iter()
                        .any(|key| find_property(parsers, key).is_some());
                let names = properties(parsers).filter(|_| !is_parser);
                let names = names.filter_map(|property| string_value(&property.value));
                self.inputs.extend(names.map(to_parser));
            }
            Some(parser) => self.inputs.extend(string_value(parser).map(to_parser)),
            None => {}
        }
        walk::walk_object_expression(self, object);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        let cases = [
            ("a", "eslint-config", "eslint-config-a"),
            ("a/b", "eslint-config", "eslint-config-a"),
            ("eslint-config-a/b", "eslint-config", "eslint-config-a/b"),
            ("@a", "eslint-config", "@a/eslint-config"),
            ("@a/b", "eslint-config", "@a/eslint-config-b"),
            ("@a/b/c", "eslint-config", "@a/eslint-config-b/c"),
            ("@a/eslint-config", "eslint-config", "@a/eslint-config"),
            ("plugin:a/b", "eslint-plugin", "eslint-plugin-a"),
            ("plugin:@a/b", "eslint-plugin", "@a/eslint-plugin"),
            ("plugin:@a/b/c", "eslint-plugin", "@a/eslint-plugin-b/c"),
            ("eslint:recommended", "eslint-config", "eslint"),
        ];
        for (name, kind, expected) in cases {
            assert_eq!(resolve_name(name, kind), expected, "{name}");
        }
    }
}
