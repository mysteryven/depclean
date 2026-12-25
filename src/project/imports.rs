//! Finds what a file refers to, and which exports of it are used.

use std::collections::HashMap;

use oxc_ast::{ast::*, AstKind};
use oxc_ast_visit::{walk, Visit};
use oxc_semantic::{NodeId, Semantic, SymbolId};
use oxc_span::{GetSpan, SourceType};

use super::{
    calls::Calls,
    comments::{self, Tags},
    decorators,
    exports::{self, Export},
    lines::{Lines, Position},
    mocks,
    path::is_declaration,
    pino,
    resolve::is_package,
};
use crate::scan;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Import,
    /// Started or read on its own, such as `new Worker(...)`. Nothing uses what
    /// it exports.
    Entry,
    /// `declare module "a"`, which adds to a module that may not be a file.
    Augment,
}

/// How a file uses another one.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Use {
    /// `import { name as alias }`
    Named { name: String, alias: Option<String> },
    /// `import * as name`
    Namespace(String),
    /// `export { name as alias } from`, or `*` for `export * from`.
    ReExport { name: String, alias: Option<String> },
    /// `export * as name from`
    ReExportNamespace(String),
    /// `name.member`, with the local name, or only the name if it's passed on.
    Member(String),
    /// All members of an export are read.
    Enumerated(String),
}

/// Everything in the file can be used.
pub const OPAQUE: &str = "__opaque";
/// `lazy(() => import("a"))` uses the default export, if there is one.
pub const LOADER: &str = "__loader-default";
pub const STAR: &str = "*";

impl Use {
    pub fn named(name: &str) -> Self {
        Self::Named {
            name: name.to_string(),
            alias: None,
        }
    }

    pub fn opaque() -> Self {
        Self::named(OPAQUE)
    }

    fn import(name: &str, local: &str) -> Self {
        Self::Named {
            name: name.to_string(),
            alias: (name != local).then(|| local.to_string()),
        }
    }

    pub fn re_export(name: &str, exported: &str) -> Self {
        Self::ReExport {
            name: name.to_string(),
            alias: (name != exported).then(|| exported.to_string()),
        }
    }
}

#[derive(Debug)]
pub struct Import {
    pub specifier: String,
    pub position: Position,
    /// The first name that isn't only a type, or the specifier.
    pub first: Position,
    pub kind: Kind,
    pub uses: Vec<Use>,
    pub is_type_only: bool,
    /// From `import()`.
    pub is_dynamic: bool,
    /// Nothing is wrong if there is no such file.
    pub is_optional: bool,
    /// From `import()` in a `try` block with a `catch`.
    pub is_caught: bool,
    pub tags: Tags,
}

impl Import {
    pub fn name_of_kind(&self) -> &'static str {
        if self.is_dynamic {
            return "dynamicImport";
        }
        match self.uses.first() {
            None => "sideEffectImport",
            Some(Use::ReExport { name, .. }) if name == STAR => "reExportStar",
            Some(Use::ReExportNamespace(_)) => "reExportNS",
            Some(Use::ReExport { alias, .. }) => match alias {
                Some(_) => "reExportAs",
                None => "reExport",
            },
            Some(Use::Namespace(_)) => "importNS",
            Some(Use::Named { alias: Some(_), .. }) => "importAs",
            _ => "import",
        }
    }
}

#[derive(Default)]
pub struct Module {
    pub imports: Vec<Import>,
    pub exports: Vec<Export>,
    /// Several names for the same thing.
    pub duplicates: Vec<Vec<(String, Position)>>,
    pub has_exports: bool,
    pub calls: Calls,
}

/// Returns nothing if the code is invalid.
pub fn find(path: &str, source: &str) -> Option<Module> {
    let source_type = SourceType::from_path(path).ok()?;
    let is_script = matches!(path.rsplit('.').next(), Some("js" | "cjs" | "mjs" | "jsx"));
    let source_type = source_type.with_jsx(is_script || source_type.is_jsx());
    let read = |semantic: &Semantic| read(semantic, is_script);
    let found = scan::parse_with_nodes(source, source_type, read);
    let found = found.or_else(|| match is_script && !is_declaration(path) {
        // Flow is mostly valid TypeScript.
        true => scan::parse_with_nodes(source, SourceType::ts(), read),
        false => None,
    });
    found.map(|mut module| {
        for import in &mut module.imports {
            import.is_type_only |= is_declaration(path);
        }
        module
    })
}

pub fn find_in(source: &str) -> Vec<Import> {
    let read = |semantic: &Semantic| read(semantic, false);
    let found = scan::parse_with_nodes(source, SourceType::ts(), read);
    found.unwrap_or_default().imports
}

fn read(semantic: &Semantic, is_script: bool) -> Module {
    let program = semantic.nodes().program();
    let mut finder = Finder::new(semantic);
    finder.find_imports();
    let mut module = exports::read(&mut finder, is_script);
    finder.find_uses();
    let start = program.body.first();
    let start = start.map_or(u32::MAX, |first| first.span().start);
    comments::find_imports(&mut finder, start);
    module.imports = finder.imports;
    module.calls = finder.calls;
    module
}

/// A local name for something imported.
#[derive(Clone)]
pub struct Binding {
    import: usize,
    local: String,
    imported: String,
    is_namespace: bool,
    /// From `import()`, where all of its members are names of exports.
    is_dynamic: bool,
}

/// Another name for a binding.
struct Alias {
    symbol: SymbolId,
    of: Binding,
    /// `alias.member` stands for the binding.
    member: Option<String>,
    is_accessed: bool,
}

pub struct Finder<'s, 'a> {
    pub semantic: &'s Semantic<'a>,
    pub lines: Lines<'s>,
    pub imports: Vec<Import>,
    pub bindings: HashMap<SymbolId, Binding>,
    aliases: Vec<Alias>,
    /// Aliases that are used by exporting them.
    pub exported: Vec<SymbolId>,
    has_module: bool,
    has_worker: bool,
    calls: Calls,
}

impl<'s, 'a> Finder<'s, 'a> {
    fn new(semantic: &'s Semantic<'a>) -> Self {
        let mut finder = Self {
            semantic,
            lines: Lines::new(semantic.source_text()),
            imports: Vec::new(),
            bindings: HashMap::new(),
            aliases: Vec::new(),
            exported: Vec::new(),
            has_module: false,
            has_worker: false,
            calls: Calls::default(),
        };
        for statement in &semantic.nodes().program().body {
            if let Statement::ImportDeclaration(import) = statement {
                finder.calls.read_import(import);
                match import
                    .source
                    .value
                    .as_str()
                    .map(|name| name.trim_start_matches("node:"))
                {
                    Some("module") => finder.has_module = true,
                    Some("worker_threads") => finder.has_worker = true,
                    _ => {}
                }
            }
        }
        finder
    }

    pub fn add(
        &mut self,
        specifier: Option<&str>,
        offset: u32,
        kind: Kind,
        uses: Vec<Use>,
    ) -> usize {
        let position = self.lines.position(offset);
        self.imports.push(Import {
            specifier: specifier.unwrap_or_default().to_string(),
            position,
            first: position,
            kind,
            uses,
            is_type_only: kind == Kind::Augment,
            is_dynamic: false,
            is_optional: false,
            is_caught: false,
            tags: Tags::new(),
        });
        self.imports.len() - 1
    }

    fn tags(&self, start: u32) -> Tags {
        comments::find_tags(self.semantic.source_text(), self.semantic.comments(), start)
    }

    pub fn add_use(&mut self, import: usize, used: Use) {
        let uses = &mut self.imports[import].uses;
        if !uses.contains(&used) {
            uses.push(used);
        }
    }

    /// Records that the export `name` is something imported.
    pub fn re_export(&mut self, binding: &Binding, name: &str) {
        let used = match binding.is_namespace {
            true => Use::ReExportNamespace(name.to_string()),
            false => Use::re_export(&binding.imported, name),
        };
        self.add_use(binding.import, used);
    }

    /// Records that a member of the export `path` has all of something imported.
    pub fn spread_export(&mut self, binding: &Binding, path: &str) {
        self.add_use(binding.import, Use::re_export(&binding.local, path));
    }

    /// Records `export = name`.
    pub fn assign_export(&mut self, binding: &Binding) {
        self.add_use(binding.import, Use::re_export(&binding.local, "default"));
        self.add_use(binding.import, Use::Member(binding.local.clone()));
    }

    pub fn binding_of(&self, name: &IdentifierReference) -> Option<Binding> {
        let scoping = self.semantic.scoping();
        let reference = scoping.get_reference(name.reference_id.get()?);
        self.bindings.get(&reference.symbol_id()?).cloned()
    }

    fn bind(&mut self, local: &BindingIdentifier, import: usize, imported: &str, is_dynamic: bool) {
        let binding = Binding {
            import,
            local: local.name.to_string(),
            imported: imported.to_string(),
            is_namespace: imported == STAR,
            is_dynamic: is_dynamic && imported == STAR,
        };
        self.bindings.insert(local.symbol_id(), binding);
    }

    fn find_imports(&mut self) {
        let nodes = self.semantic.nodes();
        let mut statements = nodes.program().body.iter();
        let is_module = statements.any(Statement::is_module_declaration)
            || nodes
                .iter()
                .any(|node| matches!(node.kind(), AstKind::ImportMeta(_)));
        for node in nodes.iter() {
            match node.kind() {
                AstKind::ImportDeclaration(import) => {
                    let is_top = matches!(nodes.parent_kind(node.id()), AstKind::Program(_));
                    self.read_import(import, is_top);
                }
                AstKind::ExportAllDeclaration(export) => {
                    let used = match &export.exported {
                        Some(name) => Use::ReExportNamespace(name.name().to_string()),
                        None => Use::re_export(STAR, STAR),
                    };
                    let source = &export.source;
                    let index = self.add(
                        source.value.as_str(),
                        source.span.start,
                        Kind::Import,
                        vec![used],
                    );
                    self.imports[index].is_type_only = export.export_kind.is_type();
                    if export.exported.is_some() {
                        self.imports[index].first = self.lines.position(export.span.start);
                    }
                    self.imports[index].tags = self.tags(export.span.start);
                }
                AstKind::ExportFromDeclaration(export) => {
                    let uses = export.specifiers.iter().map(|specifier| {
                        Use::re_export(&specifier.local.name(), &specifier.exported.name())
                    });
                    let uses = uses.collect();
                    let source = &export.source;
                    let index =
                        self.add(source.value.as_str(), source.span.start, Kind::Import, uses);
                    let mut names = export.specifiers.iter();
                    let first = names.find(|name| !name.export_kind.is_type());
                    self.read_first(
                        index,
                        first.map(|name| name.span.start),
                        export.export_kind.is_type()
                            || first.is_none() && !export.specifiers.is_empty(),
                    );
                }
                AstKind::TSImportEqualsDeclaration(import) => {
                    if let TSModuleReference::ExternalModuleReference(module) =
                        &import.module_reference
                    {
                        let uses = vec![Use::import("default", &import.id.name)];
                        let specifier = module.expression.value.as_str();
                        let index =
                            self.add(specifier, module.expression.span.start, Kind::Import, uses);
                        self.imports[index].is_type_only = import.import_kind.is_type();
                        self.bind(&import.id, index, "default", false);
                    }
                }
                AstKind::TSImportType(import) => {
                    let mut uses = Vec::new();
                    if let Some(qualifier) = &import.qualifier {
                        let names = qualified_names(qualifier);
                        uses.push(Use::named(&names[0]));
                        uses.extend(
                            (2..=names.len()).map(|end| Use::Member(names[..end].join("."))),
                        );
                        if names.len() == 1 {
                            uses.push(Use::Member(names[0].clone()));
                        }
                    }
                    let source = &import.source;
                    let index =
                        self.add(source.value.as_str(), source.span.start, Kind::Import, uses);
                    self.imports[index].is_type_only = true;
                }
                // In a script this declares the module, instead of adding to it.
                AstKind::TSExternalModuleDeclaration(module) if is_module => {
                    let names = augmentations(module);
                    let uses = names.iter().map(|name| Use::named(name)).collect();
                    self.add(
                        module.id.value.as_str(),
                        module.id.span.start,
                        Kind::Augment,
                        uses,
                    );
                }
                AstKind::ImportExpression(import) => self.read_dynamic(node.id(), import),
                AstKind::CallExpression(call) => self.read_call(node.id(), call),
                AstKind::TaggedTemplateExpression(template) => self.calls.read_template(template),
                AstKind::NewExpression(new) => self.read_new(new),
                _ => {}
            }
        }
        for mock in mocks::find(self.semantic) {
            let uses = mock.is_loaded.then(Use::opaque).into_iter().collect();
            self.add(Some(&mock.specifier), mock.offset, Kind::Import, uses);
        }
        for (target, offset) in pino::find(self.semantic) {
            self.add(Some(target), offset, Kind::Entry, Vec::new());
        }
        for (path, offset) in decorators::find_styles(self.semantic) {
            self.add(Some(&path), offset, Kind::Import, Vec::new());
        }
    }

    /// Problems with `const { a } = require("b")` are reported at the first name.
    fn move_to_names(&mut self, import: usize, pattern: &ObjectPattern) {
        let first = pattern
            .properties
            .first()
            .map(|property| property.key.span());
        let first = first.or_else(|| Some(pattern.rest.as_ref()?.span));
        if let Some(first) = first {
            let position = self.lines.position(first.start);
            self.imports[import].position = position;
            self.imports[import].first = position;
        }
    }

    fn read_first(&mut self, import: usize, first: Option<u32>, is_type_only: bool) {
        if let Some(offset) = first {
            self.imports[import].first = self.lines.position(offset);
        }
        self.imports[import].is_type_only = is_type_only;
    }

    fn read_import(&mut self, import: &ImportDeclaration, is_top: bool) {
        let source = &import.source;
        let index = self.add(
            source.value.as_str(),
            source.span.start,
            Kind::Import,
            Vec::new(),
        );
        if !is_top {
            self.imports[index].is_type_only = true;
            return self.add_use(index, Use::opaque());
        }
        self.imports[index].tags = self.tags(import.span.start);
        let mut names = import.specifiers.iter().flatten();
        let first = names.find(|name| {
            !matches!(name, ImportDeclarationSpecifier::ImportSpecifier(name) if name.import_kind.is_type())
        });
        let has_names = import
            .specifiers
            .as_ref()
            .is_some_and(|names| !names.is_empty());
        self.read_first(
            index,
            first.map(|name| name.local().span.start),
            import.import_kind.is_type() || first.is_none() && has_names,
        );
        for specifier in import.specifiers.iter().flatten() {
            let (name, local) = match specifier {
                ImportDeclarationSpecifier::ImportSpecifier(specifier) => {
                    (specifier.imported.name().to_string(), &specifier.local)
                }
                ImportDeclarationSpecifier::ImportDefaultSpecifier(specifier) => {
                    ("default".to_string(), &specifier.local)
                }
                ImportDeclarationSpecifier::ImportNamespaceSpecifier(specifier) => {
                    self.add_use(index, Use::Namespace(specifier.local.name.to_string()));
                    self.bind(&specifier.local, index, STAR, false);
                    continue;
                }
            };
            self.add_use(index, Use::import(&name, &local.name));
            self.bind(local, index, &name, false);
        }
    }

    fn read_dynamic(&mut self, id: NodeId, import: &ImportExpression) {
        let Some(specifier) = expression_text(&import.source) else {
            return;
        };
        let index = self.add(
            Some(specifier),
            import.source.span().start,
            Kind::Import,
            Vec::new(),
        );
        self.imports[index].is_dynamic = true;
        self.imports[index].is_caught = self.is_caught(id);
        let nodes = self.semantic.nodes();
        let (mut child, mut parent) = (id, nodes.parent_id(id));
        let is_awaited = matches!(nodes.kind(parent), AstKind::AwaitExpression(_));
        if is_awaited {
            (child, parent) = (parent, nodes.parent_id(parent));
        }
        match nodes.kind(parent) {
            // Nothing else of the module is in use.
            AstKind::CallExpression(call) if self.is_replaced(call) => return,
            AstKind::VariableDeclarator(declarator) => {
                let is_named = matches!(declarator.id, BindingPattern::BindingIdentifier(_));
                if is_awaited || !is_named {
                    return self.bind_dynamic(&declarator.id, index);
                }
            }
            AstKind::StaticMemberExpression(member) if is_awaited => {
                return self.read_member_of(index, &member.property.name);
            }
            AstKind::ComputedMemberExpression(member) if is_awaited => {
                if let Some(name) = expression_text(&member.expression) {
                    return self.read_member_of(index, name);
                }
            }
            AstKind::StaticMemberExpression(member) if member.property.name == "then" => {
                if let AstKind::CallExpression(call) = nodes.parent_kind(parent) {
                    let params = match call.arguments.first() {
                        Some(Argument::ArrowFunctionExpression(function)) => Some(&function.params),
                        Some(Argument::FunctionExpression(function)) => Some(&function.params),
                        _ => None,
                    };
                    let param = params.and_then(|params| params.items.first());
                    if let Some(param) = param {
                        return self.bind_dynamic(&param.pattern, index);
                    }
                }
            }
            AstKind::ArrayExpression(array) => {
                let span = nodes.kind(child).span();
                let mut before = array.elements.iter();
                let mut before = before.by_ref().take_while(|element| element.span() != span);
                let has_spread = before.any(|element| element.is_spread());
                let pattern = self.awaited_together(parent).filter(|_| !has_spread);
                if let Some(pattern) = pattern {
                    let mut elements = array.elements.iter();
                    let position = elements.position(|element| element.span() == span);
                    let element = position.and_then(|position| pattern.elements.get(position));
                    if let Some(Some(element)) = element {
                        self.bind_dynamic(element, index);
                    }
                    return;
                }
            }
            AstKind::ArrowFunctionExpression(_) => {
                let outer = nodes.parent_kind(parent);
                if matches!(outer, AstKind::CallExpression(call) if call.callee.span() != nodes.kind(parent).span())
                {
                    return self.add_use(index, Use::named(LOADER));
                }
            }
            _ => {}
        }
        self.add_use(index, Use::opaque());
    }

    /// Whether it's `vi.mock(import("./a"), () => ({ ... }))` for tests, without
    /// the exports of the module.
    fn is_replaced(&self, call: &CallExpression) -> bool {
        let Expression::StaticMemberExpression(member) = &call.callee else {
            return false;
        };
        let Expression::Identifier(object) = &member.object else {
            return false;
        };
        let Some(Argument::ArrowFunctionExpression(function)) = call.arguments.get(1) else {
            return false;
        };
        let body = function
            .get_expression()
            .map(Expression::without_parentheses);
        let Some(Expression::ObjectExpression(exports)) = body else {
            return false;
        };
        let mut properties = exports.properties.iter();
        let is_plain = !function.r#async
            && function.params.is_empty()
            && !properties.any(|property| property.is_spread());
        is_plain
            && matches!(member.property.name.as_str(), "mock" | "doMock")
            && self.is_test_api(object)
    }

    /// Whether a name is an import of what mocks modules in Vitest or Rstest.
    fn is_test_api(&self, name: &IdentifierReference) -> bool {
        let known = [
            ("vitest", "vi"),
            ("@rstest/core", "rs"),
            ("@rstest/core", "rstest"),
        ];
        is_imported(self.semantic, name, &known)
    }

    fn read_member_of(&mut self, import: usize, name: &str) {
        self.add_use(import, Use::named(name));
        self.add_use(import, Use::Enumerated(name.to_string()));
    }

    /// Whether the function that has this `import()` handles that it fails.
    fn is_caught(&self, id: NodeId) -> bool {
        let nodes = self.semantic.nodes();
        let mut child = nodes.kind(id).span();
        let mut is_awaited = false;
        for (depth, parent) in nodes.ancestor_kinds(id).enumerate() {
            match parent {
                AstKind::AwaitExpression(_) => is_awaited = true,
                AstKind::ArrayExpression(_) if depth == 0 => {}
                AstKind::CallExpression(call) if !is_awaited => {
                    let is_all = matches!(&call.callee, Expression::StaticMemberExpression(member)
                        if matches!(&member.object, Expression::Identifier(name) if name.name == "Promise"));
                    if !is_all || depth != 1 {
                        return false;
                    }
                }
                _ if !is_awaited => return false,
                AstKind::Function(_) | AstKind::ArrowFunctionExpression(_) => return false,
                AstKind::TryStatement(statement)
                    if statement.handler.is_some() && statement.block.span == child =>
                {
                    return true;
                }
                _ => {}
            }
            child = parent.span();
        }
        false
    }

    /// The pattern of `const [a, b] = await Promise.all([...])`.
    fn awaited_together(&self, array: NodeId) -> Option<&'s ArrayPattern<'a>> {
        let nodes = self.semantic.nodes();
        let call = nodes.parent_id(array);
        let AstKind::CallExpression(all) = nodes.kind(call) else {
            return None;
        };
        let member = all.callee.as_member_expression()?;
        let is_all = member_name(member) == Some("all")
            && matches!(member.object(), Expression::Identifier(name) if name.name == "Promise");
        let awaited = nodes.parent_id(call);
        if !is_all || !matches!(nodes.kind(awaited), AstKind::AwaitExpression(_)) {
            return None;
        }
        match nodes.parent_kind(awaited) {
            AstKind::VariableDeclarator(declarator) => match &declarator.id {
                BindingPattern::ArrayPattern(pattern) => Some(pattern),
                _ => None,
            },
            _ => None,
        }
    }

    fn bind_dynamic(&mut self, pattern: &BindingPattern, import: usize) {
        match pattern {
            BindingPattern::BindingIdentifier(local) => {
                self.add_use(import, Use::import("default", &local.name));
                self.bind(local, import, STAR, true);
            }
            BindingPattern::ObjectPattern(pattern) => {
                self.move_to_names(import, pattern);
                for property in &pattern.properties {
                    let Some(name) = key_name(&property.key) else {
                        continue;
                    };
                    if let BindingPattern::BindingIdentifier(local) = &property.value {
                        self.add_use(import, Use::import(&name, &local.name));
                        self.bind(local, import, &name, true);
                    } else {
                        self.add_use(import, Use::named(&name));
                    }
                }
                let rest = pattern.rest.as_ref().map(|rest| &rest.argument);
                if let Some(BindingPattern::BindingIdentifier(local)) = rest {
                    self.add_use(import, Use::Namespace(local.name.to_string()));
                    self.bind(local, import, STAR, true);
                }
            }
            _ => self.add_use(import, Use::opaque()),
        }
    }

    fn read_call(&mut self, id: NodeId, call: &CallExpression) {
        self.calls.read_call(call);
        let first = call.arguments.first();
        let start = first.map_or(call.span.start, |first| first.span().start);
        let Some(specifier) = first.and_then(argument_text) else {
            // `fork(path.join(__dirname, "a.js"))`
            let is_start = matches!(
                self.calls.process_method(&call.callee),
                Some("fork" | "spawn" | "spawnSync" | "execFile" | "execFileSync")
            );
            if let Some(path) = first.and_then(path_in_dir) {
                if is_start {
                    self.add(Some(&path), start, Kind::Entry, Vec::new());
                }
            }
            return;
        };
        let specifier = Some(specifier);
        match &call.callee {
            Expression::Identifier(name) if name.name == "require" => {
                if call.arguments.len() == 1 {
                    self.read_require(id, specifier, start);
                }
            }
            Expression::Identifier(name)
                if is_imported(self.semantic, name, &[("@embroider/macros", "importSync")]) =>
            {
                self.add(specifier, start, Kind::Import, vec![Use::opaque()]);
            }
            Expression::StaticMemberExpression(member) if member.property.name == "resolve" => {
                let is_resolver = match &member.object {
                    Expression::Identifier(object) => object.name == "require",
                    object => matches!(object, Expression::ImportMeta(_)),
                };
                if is_resolver {
                    self.add(specifier, start, Kind::Entry, Vec::new());
                }
            }
            // Without a `*`, this is an import.
            Expression::StaticMemberExpression(member) if member.property.name == "glob" => {
                let is_import = specifier.is_some_and(|specifier| {
                    specifier.starts_with('#') && !specifier.contains('*')
                });
                if is_import && matches!(member.object, Expression::ImportMeta(_)) {
                    self.add(specifier, start, Kind::Entry, Vec::new());
                }
            }
            callee if self.has_module => {
                let method = match callee {
                    Expression::StaticMemberExpression(member) => {
                        let is_module = matches!(&member.object, Expression::Identifier(object) if object.name == "module");
                        is_module.then_some(member.property.name.as_str())
                    }
                    callee => method_name(callee),
                };
                let is_file = specifier.is_some_and(|specifier| specifier.starts_with('.'));
                let is_wanted = match method {
                    // Without the URL of the file, it's relative to something else.
                    Some("register") => !is_file || is_url_of_file(call.arguments.get(1)),
                    Some("findPackageJSON") => specifier
                        .is_some_and(|specifier| is_package(specifier) && !has_scheme(specifier)),
                    _ => false,
                };
                if is_wanted {
                    self.add(specifier, start, Kind::Entry, Vec::new());
                }
            }
            _ => {}
        }
    }

    fn read_require(&mut self, id: NodeId, specifier: Option<&str>, start: u32) {
        let index = self.add(specifier, start, Kind::Import, vec![Use::named("default")]);
        let nodes = self.semantic.nodes();
        let mut parent = nodes.parent_id(id);
        while is_assertion(nodes.kind(parent)) {
            parent = nodes.parent_id(parent);
        }
        match nodes.kind(parent) {
            AstKind::VariableDeclarator(declarator) => {
                let declaration = nodes.parent_kind(parent).span();
                self.imports[index].tags = self.tags(declaration.start);
                self.calls
                    .read_require(specifier.unwrap_or_default(), &declarator.id);
                match &declarator.id {
                    BindingPattern::BindingIdentifier(local) => {
                        self.add_use(index, Use::import("default", &local.name));
                    }
                    BindingPattern::ObjectPattern(pattern) => {
                        self.move_to_names(index, pattern);
                        for property in &pattern.properties {
                            let Some(name) = key_name(&property.key) else {
                                continue;
                            };
                            let local = match &property.value {
                                BindingPattern::BindingIdentifier(local) => local.name.as_str(),
                                _ => &name,
                            };
                            self.add_use(index, Use::import(&name, local));
                        }
                        let rest = pattern.rest.as_ref().map(|rest| &rest.argument);
                        if let Some(BindingPattern::BindingIdentifier(local)) = rest {
                            self.add_use(index, Use::Namespace(local.name.to_string()));
                        }
                    }
                    _ => {}
                }
            }
            AstKind::StaticMemberExpression(member) => {
                // `exports.a = require("b").c` only passes it on.
                let is_passed_on = matches!(
                    nodes.parent_kind(parent),
                    AstKind::AssignmentExpression(assignment) if exports::exported_name(&assignment.left).is_some()
                );
                if !is_passed_on {
                    self.add_use(index, Use::named(&member.property.name));
                }
            }
            AstKind::ComputedMemberExpression(member) => {
                if let Some(name) = expression_text(&member.expression) {
                    self.add_use(index, Use::named(name));
                }
            }
            _ => {}
        }
    }

    fn read_new(&mut self, new: &NewExpression) {
        let Expression::Identifier(callee) = &new.callee else {
            return;
        };
        let first = new.arguments.first();
        let start = first.map_or(new.span.start, |first| first.span().start);
        // `new URL("./a.js", import.meta.url)`
        if callee.name == "URL" && is_url_of_file(new.arguments.get(1)) {
            if let Some(specifier) = first.and_then(argument_text) {
                let index = self.add(Some(specifier), start, Kind::Entry, Vec::new());
                self.imports[index].is_optional = true;
                self.imports[index].tags = self.tags(new.span.start);
            }
        } else if callee.name == "Worker" && self.has_worker {
            if let Some(path) = first.and_then(path_in_dir) {
                self.add(Some(&path), start, Kind::Entry, Vec::new());
            }
        }
    }

    fn find_uses(&mut self) {
        let mut bindings: Vec<_> = self.bindings.clone().into_iter().collect();
        bindings.sort_by_key(|(symbol, _)| *symbol);
        for (symbol, binding) in bindings {
            for reference in self.semantic.symbol_references(symbol) {
                self.read_use(&binding, reference.node_id());
            }
        }
        for mut alias in std::mem::take(&mut self.aliases) {
            for reference in self.semantic.symbol_references(alias.symbol) {
                self.read_alias(&mut alias, reference.node_id());
            }
            let is_exported = self.exported.contains(&alias.symbol);
            if alias.of.is_namespace && !alias.is_accessed && !is_exported {
                self.add_use(alias.of.import, Use::opaque());
            }
        }
    }

    /// Something else gets the whole namespace.
    fn pass_on(&mut self, binding: &Binding) {
        if binding.is_dynamic {
            self.add_use(binding.import, Use::opaque());
        } else if binding.is_namespace {
            self.add_use(binding.import, Use::Member(binding.local.clone()));
        }
    }

    fn add_alias(&mut self, id: &BindingIdentifier, of: &Binding, member: Option<String>) {
        self.aliases.push(Alias {
            symbol: id.symbol_id(),
            of: of.clone(),
            member,
            is_accessed: false,
        });
    }

    fn read_use(&mut self, binding: &Binding, id: NodeId) {
        let nodes = self.semantic.nodes();
        let span = nodes.kind(id).span();
        let parent = nodes.parent_id(id);
        let outer = nodes.parent_id(parent);
        let import = binding.import;
        match nodes.kind(parent) {
            AstKind::StaticMemberExpression(_) | AstKind::ComputedMemberExpression(_) => {
                self.read_member(binding, id);
            }
            AstKind::TSQualifiedName(_) => {
                let mut path = binding.local.clone();
                let mut parent = parent;
                while let AstKind::TSQualifiedName(name) = nodes.kind(parent) {
                    path = format!("{path}.{}", name.right.name);
                    self.add_use(import, Use::Member(path.clone()));
                    parent = nodes.parent_id(parent);
                }
            }
            AstKind::JSXMemberExpression(member) => {
                let path = format!("{}.{}", binding.local, member.property.name);
                self.add_use(import, Use::Member(path));
            }
            AstKind::TSTypeReference(_) | AstKind::TSTypeQuery(_) => {
                self.add_use(import, Use::Member(binding.local.clone()));
            }
            AstKind::VariableDeclarator(declarator) => match &declarator.id {
                BindingPattern::BindingIdentifier(local) => {
                    self.add_alias(local, binding, None);
                    self.pass_on(binding);
                }
                BindingPattern::ObjectPattern(pattern) => {
                    self.destructure(binding, pattern, &[]);
                }
                _ => {}
            },
            AstKind::ConditionalExpression(condition) if condition.test.span() != span => {
                if let AstKind::VariableDeclarator(declarator) = nodes.kind(outer) {
                    if let BindingPattern::BindingIdentifier(local) = &declarator.id {
                        self.add_alias(local, binding, None);
                        self.pass_on(binding);
                    }
                }
            }
            AstKind::AssignmentPattern(pattern) if pattern.right.span() == span => {
                if let BindingPattern::BindingIdentifier(local) = &pattern.left {
                    self.add_alias(local, binding, None);
                }
                self.add_use(
                    import,
                    match binding.is_namespace {
                        true => Use::opaque(),
                        false => Use::Member(binding.local.clone()),
                    },
                );
            }
            AstKind::SpreadElement(_) => {
                if let AstKind::VariableDeclarator(declarator) = nodes.parent_kind(outer) {
                    if let BindingPattern::BindingIdentifier(local) = &declarator.id {
                        self.add_alias(local, binding, None);
                    }
                }
                self.pass_on(binding);
            }
            AstKind::ObjectProperty(property) if !property.computed => {
                match nodes.parent_kind(outer) {
                    AstKind::VariableDeclarator(declarator) if binding.is_namespace => {
                        self.add_use(import, Use::Member(binding.local.clone()));
                        if let BindingPattern::BindingIdentifier(local) = &declarator.id {
                            let member = key_name(&property.key);
                            self.add_alias(local, binding, member);
                        }
                    }
                    AstKind::CallExpression(_) | AstKind::ExportDefaultDeclaration(_) => {
                        self.pass_on(binding);
                    }
                    _ => {}
                }
            }
            AstKind::CallExpression(call) if call.callee.span() != span => {
                let is_object = matches!(&call.callee, Expression::StaticMemberExpression(member)
                    if matches!(&member.object, Expression::Identifier(name) if name.name == "Object")
                        && matches!(member.property.name.as_str(), "keys" | "values" | "entries" | "getOwnPropertyNames"));
                match (is_object, binding.is_namespace) {
                    (true, true) => self.add_use(import, Use::opaque()),
                    (true, false) => {
                        self.add_use(import, Use::Member(binding.local.clone()));
                        self.add_use(import, Use::Enumerated(binding.imported.clone()));
                    }
                    (false, _) => self.pass_on(binding),
                }
            }
            AstKind::ForInStatement(statement) if statement.right.span() == span => {
                self.add_use(
                    import,
                    match binding.is_namespace {
                        true => Use::opaque(),
                        false => Use::Enumerated(binding.imported.clone()),
                    },
                );
            }
            AstKind::ForOfStatement(_) | AstKind::ArrayExpression(_) if binding.is_namespace => {
                if matches!(nodes.kind(outer), AstKind::CallExpression(_)) {
                    self.pass_on(binding);
                }
                self.add_use(import, Use::opaque());
            }
            AstKind::ReturnStatement(_) => self.pass_on(binding),
            AstKind::AssignmentExpression(_) if binding.is_dynamic => self.pass_on(binding),
            _ => {}
        }
    }

    /// Reads the chain of members that starts at a binding.
    fn read_member(&mut self, binding: &Binding, id: NodeId) {
        let import = binding.import;
        let (names, end, last) = self.member_path(id);
        let is_number = |text: &str| text.parse::<u32>().is_ok();
        let path_to = |names: &[String]| {
            let names =
                std::iter::once(binding.local.as_str()).chain(names.iter().map(String::as_str));
            Use::Member(names.collect::<Vec<_>>().join("."))
        };
        for end in 1..=names.len() {
            match binding.is_dynamic {
                true if end == 1 => self.add_use(import, Use::named(&names[0])),
                true => self.add_use(import, Use::Member(names[..end].join("."))),
                false => self.add_use(import, path_to(&names[..end])),
            }
        }
        let text = match &last {
            Some(Some(text)) if !is_number(text) => Some(text.clone()),
            _ => None,
        };
        match (names.len(), last, text) {
            (0 | 1, Some(_), Some(text)) if names.is_empty() || binding.is_namespace => {
                match binding.is_dynamic && names.is_empty() {
                    true => self.add_use(import, Use::named(&text)),
                    false => self.add_use(import, path_to(&[names.clone(), vec![text]].concat())),
                }
            }
            (0, Some(Some(number)), None) if binding.is_namespace => {
                self.add_use(import, path_to(&[number]));
            }
            (0, Some(_), None) => self.add_use(
                import,
                match binding.is_namespace {
                    true => Use::opaque(),
                    false => Use::Enumerated(binding.imported.clone()),
                },
            ),
            (1, Some(_), None) if binding.is_namespace => {
                self.add_use(import, Use::Enumerated(names[0].clone()));
            }
            _ => {}
        }
        // `const { a } = binding.member`
        if let AstKind::VariableDeclarator(declarator) = self.semantic.nodes().parent_kind(end) {
            if let BindingPattern::ObjectPattern(pattern) = &declarator.id {
                self.destructure(binding, pattern, &names);
            }
        }
    }

    /// The static members from a node on, the last node of them, and what a
    /// computed member after them has as its text.
    #[allow(clippy::type_complexity)]
    pub fn member_path(&self, id: NodeId) -> (Vec<String>, NodeId, Option<Option<String>>) {
        let nodes = self.semantic.nodes();
        let (mut names, mut child) = (Vec::new(), id);
        loop {
            let parent = nodes.parent_id(child);
            let span = nodes.kind(child).span();
            match nodes.kind(parent) {
                AstKind::StaticMemberExpression(member) if member.object.span() == span => {
                    names.push(member.property.name.to_string());
                    child = parent;
                }
                AstKind::ComputedMemberExpression(member) if member.object.span() == span => {
                    let text = expression_text(&member.expression).map(String::from);
                    return (names, parent, Some(text));
                }
                AstKind::ChainExpression(_) => child = parent,
                _ => return (names, child, None),
            }
        }
    }

    fn destructure(&mut self, binding: &Binding, pattern: &ObjectPattern, path: &[String]) {
        let import = binding.import;
        let root = match binding.is_namespace {
            true => &binding.local,
            false => &binding.imported,
        };
        let prefix = std::iter::once(root).chain(path).cloned();
        let prefix = prefix.collect::<Vec<_>>().join(".");
        for property in &pattern.properties {
            let Some(name) = key_name(&property.key) else {
                continue;
            };
            if !binding.is_dynamic {
                self.add_use(import, Use::Member(format!("{prefix}.{name}")));
            } else if path.is_empty() {
                self.add_use(import, Use::named(&name));
            }
        }
        if pattern.rest.is_some() && binding.is_namespace && path.is_empty() {
            self.add_use(import, Use::opaque());
        }
    }

    fn read_alias(&mut self, alias: &mut Alias, id: NodeId) {
        let (mut names, _, last) = self.member_path(id);
        if let Some(member) = &alias.member {
            if names.first() != Some(member) {
                return;
            }
            names.remove(0);
        }
        let name = names.into_iter().next().or(last.clone().flatten());
        let used = match name.filter(|name| name.parse::<u32>().is_err()) {
            Some(name) => Use::Member(format!("{}.{name}", alias.of.local)),
            None if last.is_some() && alias.member.is_none() => {
                Use::Enumerated(alias.of.imported.clone())
            }
            None => return,
        };
        alias.is_accessed = true;
        self.add_use(alias.of.import, used);
    }
}

/// `import.meta.url`
fn is_url_of_file(argument: Option<&Argument>) -> bool {
    matches!(argument, Some(Argument::StaticMemberExpression(member))
        if member.property.name == "url" && matches!(member.object, Expression::ImportMeta(_)))
}

/// Whether it is a URL, such as `file:///a.js`.
fn has_scheme(specifier: &str) -> bool {
    let scheme = specifier.split_once(':').map(|(scheme, _)| scheme);
    scheme.is_some_and(|scheme| {
        let is_known = |char: char| char.is_ascii_alphanumeric() || "+.-".contains(char);
        scheme.starts_with(|char: char| char.is_ascii_alphabetic()) && scheme.chars().all(is_known)
    })
}

fn is_assertion(kind: AstKind) -> bool {
    matches!(
        kind,
        AstKind::TSAsExpression(_)
            | AstKind::TSSatisfiesExpression(_)
            | AstKind::TSNonNullExpression(_)
            | AstKind::TSTypeAssertion(_)
            | AstKind::ParenthesizedExpression(_)
    )
}

fn qualified_names(qualifier: &TSImportTypeQualifier) -> Vec<String> {
    match qualifier {
        TSImportTypeQualifier::Identifier(name) => vec![name.name.to_string()],
        TSImportTypeQualifier::QualifiedName(name) => {
            let mut names = qualified_names(&name.left);
            names.push(name.right.name.to_string());
            names
        }
    }
}

/// The types that `declare module "./a" { ... }` uses without declaring them.
fn augmentations(module: &TSExternalModuleDeclaration) -> Vec<String> {
    #[derive(Default)]
    struct Types(Vec<String>);
    impl<'a> Visit<'a> for Types {
        fn visit_ts_type_name(&mut self, name: &TSTypeName<'a>) {
            if let TSTypeName::IdentifierReference(name) = name {
                self.0.push(name.name.to_string());
            }
            walk::walk_ts_type_name(self, name);
        }
    }
    let Some(body) = &module.body else {
        return Vec::new();
    };
    let mut types = Types::default();
    types.visit_ts_module_block(body);
    let declared: Vec<&str> = body.body.iter().filter_map(declared_name).collect();
    types.0.retain(|name| !declared.contains(&name.as_str()));
    types.0
}

fn declared_name<'b>(statement: &'b Statement) -> Option<&'b str> {
    let id = match statement {
        Statement::ExportDeclaration(export) => export.declaration.id(),
        statement => statement.as_declaration().and_then(Declaration::id),
    };
    id.map(|id| id.name.as_str())
}

pub fn expression_text<'b>(expression: &'b Expression) -> Option<&'b str> {
    match expression {
        Expression::StringLiteral(text) => text.value.as_str(),
        Expression::TemplateLiteral(text) if text.expressions.is_empty() => {
            text.quasis.first()?.value.cooked.as_ref()?.as_str()
        }
        _ => None,
    }
}

/// The name of a property, unless it's computed from something.
pub fn key_name(key: &PropertyKey) -> Option<String> {
    let name = key.static_name()?;
    name.as_str().map(String::from)
}

pub fn member_name<'b>(member: &'b MemberExpression) -> Option<&'b str> {
    member.static_property_name()?.as_str()
}

/// The module and the name in it that a local name, or a member of it, stands for.
fn origin<'a>(
    semantic: &Semantic<'a>,
    name: &IdentifierReference,
    member: Option<&'a str>,
) -> Option<(&'a str, &'a str)> {
    let scoping = semantic.scoping();
    let symbol = scoping.get_reference(name.reference_id()).symbol_id()?;
    let id = scoping.symbol_declaration(symbol);
    let AstKind::ImportDeclaration(import) = semantic.nodes().parent_kind(id) else {
        return None;
    };
    let imported = match (semantic.nodes().kind(id), member) {
        (AstKind::ImportSpecifier(specifier), None) => match &specifier.imported {
            ModuleExportName::IdentifierName(name) => name.name.as_str(),
            _ => return None,
        },
        (AstKind::ImportNamespaceSpecifier(_), Some(member)) => member,
        _ => return None,
    };
    Some((import.source.value.as_str()?, imported))
}

/// Whether a name is an import of one of these, given as module and name.
pub fn is_imported(
    semantic: &Semantic,
    name: &IdentifierReference,
    wanted: &[(&str, &str)],
) -> bool {
    origin(semantic, name, None).is_some_and(|found| wanted.contains(&found))
}

/// What `a` or `a.b` stands for, as module and name.
pub fn origin_of<'a>(
    semantic: &Semantic<'a>,
    value: &Expression<'a>,
) -> Option<(&'a str, &'a str)> {
    match value {
        Expression::Identifier(name) => origin(semantic, name, None),
        Expression::StaticMemberExpression(member) => match &member.object {
            Expression::Identifier(name) => {
                origin(semantic, name, Some(member.property.name.as_str()))
            }
            _ => None,
        },
        _ => None,
    }
}

pub fn argument_text<'b>(argument: &'b Argument) -> Option<&'b str> {
    argument.as_expression().and_then(expression_text)
}

fn method_name<'b>(callee: &'b Expression) -> Option<&'b str> {
    match callee {
        Expression::Identifier(name) => Some(name.name.as_str()),
        Expression::StaticMemberExpression(member) => Some(member.property.name.as_str()),
        _ => None,
    }
}

/// The path of `join(__dirname, "a", "b.js")`.
fn path_in_dir(argument: &Argument) -> Option<String> {
    let Argument::CallExpression(call) = argument else {
        return None;
    };
    let is_join = matches!(method_name(&call.callee), Some("join" | "resolve"));
    let (first, rest) = call.arguments.split_first()?;
    let is_dir = matches!(first, Argument::Identifier(name) if name.name == "__dirname");
    if !is_join || !is_dir || rest.is_empty() {
        return None;
    }
    let parts: Option<Vec<&str>> = rest.iter().map(argument_text).collect();
    Some(format!("./{}", parts?.join("/")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(path: &str, source: &str, kind: Kind) -> Vec<String> {
        let found = find(path, source).unwrap().imports.into_iter();
        let found = found.filter(|found| found.kind == kind);
        found.map(|found| found.specifier).collect()
    }

    fn uses(source: &str) -> Vec<Use> {
        let found = find("a.tsx", source).unwrap().imports;
        found.into_iter().flat_map(|import| import.uses).collect()
    }

    fn member(path: &str) -> Use {
        Use::Member(path.to_string())
    }

    #[test]
    fn finds_imports() {
        let source = "/// <reference path=\"./r.d.ts\" />
            import a from './a'; export * from './b'; import './c'; import d = require('./d');
            import(`./e`); require('./f'); let g: import('./g').G; /** @type {import('./h')} */
            // import('./no')
            /** @import { I } from './i' */";
        let mut found = texts("a.ts", source, Kind::Import);
        found.sort();
        let expected = [
            "./a", "./b", "./c", "./d", "./e", "./f", "./g", "./h", "./i", "./r.d.ts",
        ];
        assert_eq!(found, expected);
    }

    #[test]
    fn finds_entries() {
        let source = "import { Worker } from 'node:worker_threads';
            new URL('./a.js', import.meta.url); require.resolve('./b'); import.meta.resolve('./c');
            new Worker(path.join(__dirname, 'd', 'e.js'));";
        let expected = ["./a.js", "./b", "./c", "./d/e.js"];
        assert_eq!(texts("a.js", source, Kind::Entry), expected);
    }

    #[test]
    fn finds_members_of_a_namespace() {
        let namespace = || Use::Namespace("n".to_string());
        let read = |code: &str| uses(&format!("import * as n from './a'; {code}"));
        assert_eq!(
            read("n.a.b; n['c']"),
            [namespace(), member("n.a"), member("n.a.b"), member("n.c")]
        );
        assert_eq!(read("n[x]"), [namespace(), Use::opaque()]);
        assert_eq!(read("f(n)"), [namespace(), member("n")]);
        assert_eq!(read("const { a } = n"), [namespace(), member("n.a")]);
        assert_eq!(read("<n.A />"), [namespace(), member("n.A")]);
        // Another variable with the same name
        assert_eq!(read("(n) => n.a"), [namespace()]);
        assert_eq!(
            read("const m = n; m.a"),
            [namespace(), member("n"), member("n.a")]
        );
        assert_eq!(
            read("const m = n"),
            [namespace(), member("n"), Use::opaque()]
        );
    }

    #[test]
    fn finds_what_a_dynamic_import_uses() {
        assert_eq!(
            uses("(await import('./a')).b"),
            [Use::named("b"), Use::Enumerated("b".to_string())]
        );
        assert_eq!(
            uses("const { a, b: c } = await import('./a')"),
            [Use::named("a"), Use::import("b", "c")]
        );
        assert_eq!(
            uses("const m = await import('./a'); m.b"),
            [Use::import("default", "m"), Use::named("b")]
        );
        assert_eq!(
            uses("import('./a').then((m) => m.b)"),
            [Use::import("default", "m"), Use::named("b")]
        );
        assert_eq!(uses("lazy(() => import('./a'))"), [Use::named(LOADER)]);
        assert_eq!(uses("import('./a')"), [Use::opaque()]);
        let all = "const [a, { b }] = await Promise.all([import('./a'), import('./b')]); a.c";
        assert_eq!(
            uses(all),
            [
                Use::import("default", "a"),
                Use::named("c"),
                Use::named("b")
            ]
        );
    }
}
