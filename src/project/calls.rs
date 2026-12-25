//! Finds the commands that code starts, and patterns for the files it loads.

use std::collections::{HashMap, HashSet};

use oxc_ast::ast::*;
use regex::Regex;

use super::{
    config::Workspace,
    imports::{argument_text, expression_text, key_name},
};
use crate::package::keys;

/// The tool that code is for. Without it, the same code means something else.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tool {
    /// Node.js and the shell of Bun and zx need no package.
    Any,
    Execa,
    NanoSpawn,
    Vite,
    Webpack,
}

/// The names of plugins in the configuration, and the packages that turn them on.
const PLUGINS: [(Tool, &str, &[&str]); 5] = [
    (Tool::Execa, "execa", &["execa"]),
    (Tool::NanoSpawn, "nano-spawn", &["nano-spawn"]),
    (Tool::Vite, "vite", &["vite", "vitest", "vite-plus"]),
    (Tool::Webpack, "webpack", &["webpack", "webpack-cli"]),
    (Tool::Webpack, "rspack", &["@rspack/core"]),
];

/// Finds the tools that any workspace has.
pub fn find_tools(workspaces: &[Workspace]) -> HashSet<Tool> {
    let is_listed = |workspace: &Workspace, name: &str| {
        let kinds = [
            "dependencies",
            "devDependencies",
            "peerDependencies",
            "optionalDependencies",
        ];
        let mut kinds = kinds.iter();
        kinds.any(|kind| {
            keys(&workspace.manifest, kind)
                .iter()
                .any(|key| key == name)
        })
    };
    let plugins = PLUGINS.iter().filter(|(_, plugin, packages)| {
        workspaces
            .iter()
            .any(|workspace| match workspace.setting(plugin) {
                Some(setting) => setting != false,
                None => packages.iter().any(|name| is_listed(workspace, name)),
            })
    });
    let tools = plugins.map(|(tool, _, _)| *tool);
    tools.chain([Tool::Any]).collect()
}

/// Where the files are that patterns stand for.
#[derive(Clone, Debug, PartialEq)]
pub enum Base {
    /// Next to the file, or in the workspace for patterns that start with `/`.
    File,
    /// A directory that is imported like a file.
    Import(String),
    /// A directory in the workspace.
    Workspace(String),
}

#[derive(Clone, Debug)]
pub struct Pattern {
    pub tool: Tool,
    pub globs: Vec<String>,
    pub base: Base,
    /// What the paths have to match, relative to the base.
    pub filter: Option<Regex>,
    /// It only gets the text of the files, so nothing uses their exports.
    pub is_text: bool,
}

/// What the calls in a file say.
#[derive(Debug, Default)]
pub struct Calls {
    pub scripts: Vec<(Tool, String)>,
    pub patterns: Vec<Pattern>,
    /// Local names for `node:child_process`.
    processes: HashSet<String>,
    /// Local names for what it exports, and the exported ones.
    process_methods: HashMap<String, String>,
    /// Local names for `node:fs/promises`.
    file_systems: HashSet<String>,
    /// Local names for its `glob`.
    globs: HashSet<String>,
}

impl Calls {
    pub fn read_import(&mut self, import: &ImportDeclaration) {
        let source = import.source.value.as_str().unwrap_or_default();
        let is_process = matches!(source, "child_process" | "node:child_process");
        if !is_process && !is_file_system(source) {
            return;
        }
        for specifier in import.specifiers.iter().flatten() {
            let local = specifier.local().name.to_string();
            match specifier {
                ImportDeclarationSpecifier::ImportSpecifier(specifier) => {
                    let name = specifier.imported.name();
                    if is_process && name != "default" {
                        self.process_methods.insert(local, name.to_string());
                    } else if is_process {
                        self.processes.insert(local);
                    } else if name == "glob" {
                        self.globs.insert(local);
                    }
                }
                _ if is_process => {
                    self.processes.insert(local);
                }
                ImportDeclarationSpecifier::ImportNamespaceSpecifier(_) => {
                    self.file_systems.insert(local);
                }
                ImportDeclarationSpecifier::ImportDefaultSpecifier(_) => {}
            }
        }
    }

    /// Reads `const names = require(specifier)`.
    pub fn read_require(&mut self, specifier: &str, names: &BindingPattern) {
        if !is_file_system(specifier) {
            return;
        }
        match names {
            BindingPattern::BindingIdentifier(local) => {
                self.file_systems.insert(local.name.to_string());
            }
            BindingPattern::ObjectPattern(pattern) => {
                for property in &pattern.properties {
                    if let BindingPattern::BindingIdentifier(local) = &property.value {
                        if key_name(&property.key).as_deref() == Some("glob") {
                            self.globs.insert(local.name.to_string());
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn add_script(&mut self, tool: Tool, script: Option<String>) {
        let script = script.filter(|script| !script.is_empty());
        if let Some(script) = script.map(|script| (tool, script)) {
            if !self.scripts.contains(&script) {
                self.scripts.push(script);
            }
        }
    }

    /// Reads the likes of `` $`command` ``.
    pub fn read_template(&mut self, template: &TaggedTemplateExpression) {
        let (name, is_called) = match &template.tag {
            Expression::Identifier(name) => (name.name.as_str(), false),
            // `$({ stdio: "inherit" })`
            Expression::CallExpression(call) => match &call.callee {
                Expression::Identifier(name) => (name.name.as_str(), true),
                _ => return,
            },
            _ => return,
        };
        let script = || template_text(&template.quasi);
        match name {
            "$" if !is_called => self.add_script(Tool::Any, Some(script())),
            "$" | "$sync" => self.add_script(Tool::Execa, Some(script())),
            "execaNode" => self.add_script(Tool::Execa, Some(format!("node {}", script()))),
            _ => {}
        }
    }

    pub fn read_call(&mut self, call: &CallExpression) {
        let Some(first) = call.arguments.first() else {
            return;
        };
        match self.process_method(&call.callee) {
            Some("exec" | "execSync") => {
                return self.add_script(Tool::Any, command_text(first));
            }
            Some("spawn" | "spawnSync" | "execFile" | "execFileSync") => {
                return self.add_script(Tool::Any, command_of(&call.arguments));
            }
            _ => {}
        }
        match &call.callee {
            Expression::Identifier(name) => match name.name.as_str() {
                "execa" | "execaSync" | "$sync" => {
                    self.add_script(Tool::Execa, command_of(&call.arguments));
                }
                "execaCommand" | "execaCommandSync" => {
                    self.add_script(Tool::Execa, command_text(first));
                }
                "execaNode" => {
                    let script = command_of(&call.arguments);
                    self.add_script(Tool::Execa, script.map(|script| format!("node {script}")));
                }
                "spawn" => self.add_script(Tool::NanoSpawn, command_of(&call.arguments)),
                name if self.globs.contains(name) => self.read_glob(call),
                _ => {}
            },
            Expression::StaticMemberExpression(member) => {
                match (&member.object, member.property.name.as_str()) {
                    (Expression::ImportMeta(_), "glob") => self.read_vite_glob(call),
                    (Expression::Identifier(object), "context") if object.name == "require" => {
                        self.read_context(call);
                    }
                    (Expression::Identifier(object), "glob")
                        if self.file_systems.contains(object.name.as_str()) =>
                    {
                        self.read_glob(call);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    /// The function of `node:child_process` that is called.
    pub fn process_method<'b>(&'b self, callee: &'b Expression) -> Option<&'b str> {
        match callee {
            Expression::Identifier(name) => {
                let method = self.process_methods.get(name.name.as_str());
                method.map(String::as_str)
            }
            Expression::StaticMemberExpression(member) => match &member.object {
                Expression::Identifier(object) if self.processes.contains(object.name.as_str()) => {
                    Some(member.property.name.as_str())
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// `import.meta.glob(["./*.js", "!./a.js"], { query: "?raw" })`
    fn read_vite_glob(&mut self, call: &CallExpression) {
        let globs = match call.arguments.first() {
            Some(Argument::ArrayExpression(array)) => {
                let items = array.elements.iter().filter_map(element_text);
                items.map(String::from).collect()
            }
            first => {
                let text = first.and_then(argument_text).map(String::from);
                text.into_iter().collect::<Vec<_>>()
            }
        };
        let options = match call.arguments.get(1) {
            Some(Argument::ObjectExpression(options)) => Some(&**options),
            _ => None,
        };
        let get = |name: &str| options.and_then(|options| find_property(options, name));
        let is_raw = |query: &str| {
            let query = query.strip_prefix('?').unwrap_or(query);
            query.split(['&', '?']).any(|part| part == "raw")
        };
        let is_text = get("as").and_then(expression_text) == Some("raw")
            || match get("query") {
                Some(Expression::ObjectExpression(query)) => {
                    find_property(query, "raw").and_then(expression_text) == Some("")
                }
                query => query.and_then(expression_text).is_some_and(is_raw),
            };
        self.add_pattern(Tool::Vite, globs, Base::File, None, is_text);
    }

    /// `glob("*.js", { cwd: "a" })`, if all of it is known.
    fn read_glob(&mut self, call: &CallExpression) {
        let globs = match call.arguments.first() {
            Some(Argument::ArrayExpression(array)) => {
                array.elements.iter().map(element_text).collect()
            }
            first => first.and_then(argument_text).map(|text| vec![text]),
        };
        let globs: Vec<String> = globs
            .unwrap_or_default()
            .into_iter()
            .map(String::from)
            .collect();
        if globs.iter().any(|glob| glob.starts_with('!')) {
            return;
        }
        let dir = match call.arguments.get(1) {
            None => Some("."),
            Some(Argument::ObjectExpression(options)) => match &options.properties[..] {
                [] => Some("."),
                [ObjectPropertyKind::ObjectProperty(_)] => {
                    find_property(options, "cwd").and_then(expression_text)
                }
                _ => None,
            },
            Some(_) => None,
        };
        if let Some(dir) = dir {
            let base = Base::Workspace(dir.to_string());
            self.add_pattern(Tool::Any, globs, base, None, false);
        }
    }

    /// `require.context("./dir", true, /\.js$/)`
    fn read_context(&mut self, call: &CallExpression) {
        let Some(dir) = call.arguments.first().and_then(argument_text) else {
            return;
        };
        let is_flat = matches!(call.arguments.get(1), Some(Argument::BooleanLiteral(is_deep)) if !is_deep.value);
        let glob = if is_flat { "*" } else { "**/*" };
        let filter = match call.arguments.get(2) {
            Some(Argument::RegExpLiteral(literal)) => {
                let is_loose = literal.regex.flags.contains(RegExpFlags::I);
                let mark = if is_loose { "(?i)" } else { "" };
                Regex::new(&format!("{mark}{}", literal.regex.pattern.text)).ok()
            }
            _ => None,
        };
        let base = Base::Import(dir.to_string());
        self.add_pattern(Tool::Webpack, vec![glob.to_string()], base, filter, false);
    }

    fn add_pattern(
        &mut self,
        tool: Tool,
        globs: Vec<String>,
        base: Base,
        filter: Option<Regex>,
        is_text: bool,
    ) {
        if !globs.is_empty() {
            self.patterns.push(Pattern {
                tool,
                globs,
                base,
                filter,
                is_text,
            });
        }
    }
}

fn is_file_system(specifier: &str) -> bool {
    matches!(specifier, "fs/promises" | "node:fs/promises")
}

fn element_text<'b>(element: &'b ArrayExpressionElement) -> Option<&'b str> {
    element.as_expression().and_then(expression_text)
}

fn find_property<'b, 'a>(
    object: &'b ObjectExpression<'a>,
    name: &str,
) -> Option<&'b Expression<'a>> {
    object
        .properties
        .iter()
        .find_map(|property| match property {
            ObjectPropertyKind::ObjectProperty(property)
                if !property.computed && key_name(&property.key).as_deref() == Some(name) =>
            {
                Some(&property.value)
            }
            _ => None,
        })
}

/// Stands for what isn't known. It's a variable, as in a script.
const UNKNOWN: &str = "$__knip__";

fn template_text(template: &TemplateLiteral) -> String {
    let texts = template.quasis.iter().map(|text| text.value.raw.as_str());
    texts.collect::<Vec<_>>().join(UNKNOWN)
}

/// The command in a string.
fn command_text(argument: &Argument) -> Option<String> {
    match argument {
        Argument::TemplateLiteral(template) if !template.expressions.is_empty() => {
            Some(template_text(template))
        }
        argument => argument_text(argument).map(String::from),
    }
}

/// The command for a program and a list of arguments. They can't be quoted, so
/// others than simple ones aren't known.
fn command_of(arguments: &[Argument]) -> Option<String> {
    let is_simple = |text: &&str| {
        let is_known = |char: char| char.is_ascii_alphanumeric() || "_@.,:/=+~-".contains(char);
        !text.is_empty() && text.chars().all(is_known)
    };
    let program = match arguments.first()? {
        Argument::StaticMemberExpression(member) => {
            let is_node = member.property.name == "execPath"
                && matches!(&member.object, Expression::Identifier(object) if object.name == "process");
            is_node.then_some("node")
        }
        argument => argument_text(argument),
    };
    let mut words = vec![program.filter(is_simple)?];
    if let Some(Argument::ArrayExpression(array)) = arguments.get(1) {
        let items = array.elements.iter().filter(|item| !item.is_spread());
        words.extend(items.map(|item| element_text(item).filter(is_simple).unwrap_or(UNKNOWN)));
    }
    Some(words.join(" "))
}
