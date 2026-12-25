use std::collections::{HashMap, HashSet};

use oxc_ast::ast::*;
use oxc_ast_visit::{walk, Visit};
use oxc_span::SourceType;

use super::File;
use crate::scan;

const LOADER: &str = "gulp-load-plugins";

/// `gulp-load-plugins` makes `gulp-a-b` available as `$.aB`.
pub fn parse(file: &File) -> Vec<String> {
    let is_gulpfile = matches!(file.name, "gulpfile.js" | "gulpfile.babel.js")
        && file.path.parent() == Some(file.root);
    if !is_gulpfile {
        return Vec::new();
    }
    let plugins: HashMap<String, &str> = file
        .deps
        .iter()
        .filter_map(|dep| Some((member_name(dep)?, dep.as_str())))
        .collect();
    let read = |program: &Program| {
        let mut finder = Finder {
            plugins: &plugins,
            loaders: HashSet::new(),
            instances: HashSet::new(),
            found: Vec::new(),
        };
        finder.visit_program(program);
        finder.found
    };
    let source_types = [SourceType::mjs().with_jsx(true), SourceType::ts()];
    let mut results = source_types
        .into_iter()
        .filter_map(|source_type| scan::parse(file.source, source_type, read).ok());
    results.next().unwrap_or_default()
}

/// The properties to reach a plugin with: `aB` for `gulp-a-b`, and `scope.aB`
/// for `@scope/gulp-a-b`.
fn member_name(dep: &str) -> Option<String> {
    let (scope, name) = match dep.strip_prefix('@') {
        Some(name) => {
            let (scope, name) = name.split_once('/')?;
            (Some(scope), name)
        }
        None => (None, dep),
    };
    let name = name.strip_prefix("gulp")?.strip_prefix(['-', '.'])?;
    let name = camel_case(name);
    Some(scope.map_or(name.clone(), |scope| format!("{scope}.{name}")))
}

/// Digits are words of their own, like in Lodash.
fn camel_case(name: &str) -> String {
    let mut result = String::new();
    let mut previous = None;
    for c in name.chars().filter(|c| c.is_ascii()) {
        let starts_word = previous.is_none_or(|previous: char| {
            !previous.is_ascii_alphanumeric()
                || previous.is_ascii_digit() != c.is_ascii_digit()
                || previous.is_ascii_lowercase() && c.is_ascii_uppercase()
        });
        previous = Some(c);
        if !c.is_ascii_alphanumeric() {
            continue;
        }
        result.push(if starts_word && !result.is_empty() {
            c.to_ascii_uppercase()
        } else {
            c.to_ascii_lowercase()
        });
    }
    result
}

struct Finder<'p> {
    plugins: &'p HashMap<String, &'p str>,
    /// Names of `gulp-load-plugins` itself.
    loaders: HashSet<String>,
    /// Names of what it returns.
    instances: HashSet<String>,
    found: Vec<String>,
}

impl Finder<'_> {
    fn is_loader(&self, expression: &Expression) -> bool {
        match expression {
            Expression::Identifier(name) => self.loaders.contains(name.name.as_str()),
            Expression::CallExpression(call) => {
                matches!(&call.callee, Expression::Identifier(callee) if callee.name == "require")
                    && matches!(call.arguments.first(), Some(Argument::StringLiteral(name)) if name.value == LOADER)
            }
            _ => false,
        }
    }

    fn is_instance(&self, expression: &Expression) -> bool {
        match expression {
            Expression::Identifier(name) => self.instances.contains(name.name.as_str()),
            Expression::CallExpression(call) => self.is_loader(&call.callee),
            _ => false,
        }
    }

    /// The properties between the instance and the end of the expression.
    fn path(&self, member: &StaticMemberExpression) -> Option<String> {
        let name = member.property.name.as_str();
        match &member.object {
            object if self.is_instance(object) => Some(name.to_string()),
            Expression::StaticMemberExpression(object) => {
                Some(format!("{}.{name}", self.path(object)?))
            }
            _ => None,
        }
    }
}

impl<'a> Visit<'a> for Finder<'_> {
    fn visit_import_declaration(&mut self, import: &ImportDeclaration<'a>) {
        if import.source.value == LOADER {
            let names = import.specifiers.iter().flatten();
            self.loaders
                .extend(names.map(|name| name.local().name.to_string()));
        }
    }

    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        if let (Some(name), Some(init)) = (declarator.id.get_identifier_name(), &declarator.init) {
            if self.is_loader(init) {
                self.loaders.insert(name.to_string());
            } else if self.is_instance(init) {
                self.instances.insert(name.to_string());
            }
        }
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        let plugin = self.path(member).and_then(|path| self.plugins.get(&path));
        self.found.extend(plugin.map(ToString::to_string));
        walk::walk_static_member_expression(self, member);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn member_names() {
        let cases = [
            ("gulp-jshint", Some("jshint")),
            ("gulp.concat", Some("concat")),
            ("gulp-this-plugin", Some("thisPlugin")),
            ("gulp-html2js", Some("html2Js")),
            ("@scope/gulp-a-b", Some("scope.aB")),
            ("gulp", None),
            ("gulpless", None),
        ];
        for (dep, expected) in cases {
            assert_eq!(member_name(dep).as_deref(), expected, "{dep}");
        }
    }
}
