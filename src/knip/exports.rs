//! Finds what a file exports.

use std::collections::{BTreeSet, HashMap, HashSet};

use oxc_ast::{ast::*, AstKind};
use oxc_ast_visit::{walk, Visit};
use oxc_semantic::{NodeId, ScopeFlags, SymbolId};
use oxc_span::{GetSpan, Span};

use super::{
    comments::{find_tags, Tags},
    imports::{argument_text, key_name, member_name, Finder, Kind, Module, Use, STAR},
};

/// Where something is, as Knip counts: in UTF-16, with lines and columns from 1.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Position {
    pub offset: usize,
    pub line: usize,
    pub column: usize,
}

#[derive(Debug)]
pub struct Member {
    pub name: String,
    pub position: Position,
    pub tags: Tags,
    pub is_used_in_file: bool,
}

#[derive(Debug)]
pub struct Export {
    pub name: String,
    /// The local name.
    pub binding: String,
    pub kind: &'static str,
    pub position: Position,
    pub members: Vec<Member>,
    pub tags: Tags,
    /// It comes from another file.
    pub is_re_export: bool,
    pub is_used_in_file: bool,
    /// `const { a, b } = c; a;` has to name `a` to leave it out.
    pub is_named_in_file: bool,
    /// Something at runtime knows it, such as a custom element.
    pub is_registered: bool,
    /// Exports with a type that needs this one.
    pub needed_by: BTreeSet<String>,
}

impl Export {
    pub fn is_type(&self) -> bool {
        matches!(self.kind, "type" | "interface" | "enum")
    }
}

pub fn read(finder: &mut Finder, is_script: bool) -> Module {
    let program = finder.semantic.nodes().program();
    let mut reader = Reader {
        source: finder.semantic.source_text(),
        lines: Vec::new(),
        finder,
        exports: Vec::new(),
        aliases: Vec::new(),
        specifiers: HashSet::new(),
        locals: HashMap::new(),
        destructured: HashSet::new(),
        types: Types::default(),
    };
    for statement in &program.body {
        reader.read_statement(statement);
    }
    if is_script {
        for node in reader.finder.semantic.nodes().iter() {
            if let AstKind::ExpressionStatement(statement) = node.kind() {
                reader.read_assignment(&statement.expression);
            }
        }
    }
    let has_exports = program.body.iter().any(is_export);
    let duplicates = reader.find_duplicates();
    reader.follow_types();
    reader.find_uses_in_file();
    Module {
        exports: reader.exports,
        duplicates,
        has_exports,
        ..Module::default()
    }
}

/// `export {}` only makes the file a module.
fn is_export(statement: &Statement) -> bool {
    match statement {
        Statement::ExportNamedDeclaration(export) => !export.specifiers.is_empty(),
        Statement::ExportFromDeclaration(export) => !export.specifiers.is_empty(),
        Statement::ExportDeclaration(_)
        | Statement::ExportDefaultDeclaration(_)
        | Statement::ExportAllDeclaration(_) => true,
        _ => false,
    }
}

struct Reader<'f, 's, 'a> {
    finder: &'f mut Finder<'s, 'a>,
    source: &'a str,
    /// Where the lines start.
    lines: Vec<usize>,
    exports: Vec<Export>,
    /// Exports of another local name, as the local name and the exported one.
    aliases: Vec<(String, String, u32)>,
    /// Names in `export { a }`.
    specifiers: HashSet<String>,
    /// The names that a local one is exported as.
    locals: HashMap<String, Vec<String>>,
    destructured: HashSet<String>,
    types: Types<'a>,
}

impl<'a> Reader<'_, '_, 'a> {
    fn position(&mut self, offset: u32) -> Position {
        if self.lines.is_empty() {
            let breaks = self.source.match_indices('\n');
            self.lines = std::iter::once(0)
                .chain(breaks.map(|(at, _)| at + 1))
                .collect();
        }
        let offset = offset as usize;
        let line = self.lines.partition_point(|start| *start <= offset);
        let length = |text: &str| match text.is_ascii() {
            true => text.len(),
            false => text.encode_utf16().count(),
        };
        Position {
            offset: length(&self.source[..offset]),
            line,
            column: length(&self.source[self.lines[line - 1]..offset]) + 1,
        }
    }

    fn tags(&self, start: u32) -> Tags {
        find_tags(self.source, self.finder.semantic.comments(), start)
    }

    fn add(&mut self, name: &str, kind: &'static str, offset: u32, tags: Tags) -> &mut Export {
        let found = self.exports.iter().position(|export| export.name == name);
        if let Some(index) = found {
            let export = &mut self.exports[index];
            export.tags.extend(tags);
            export.is_re_export = false;
            return export;
        }
        let position = self.position(offset);
        self.exports.push(Export {
            name: name.to_string(),
            binding: name.to_string(),
            kind,
            position,
            members: Vec::new(),
            tags,
            is_re_export: false,
            is_used_in_file: false,
            is_named_in_file: false,
            is_registered: false,
            needed_by: BTreeSet::new(),
        });
        self.exports.last_mut().unwrap()
    }

    fn read_statement(&mut self, statement: &'a Statement<'a>) {
        match statement {
            Statement::ExportFromDeclaration(export) => {
                let tags = self.tags(export.span.start);
                for specifier in &export.specifiers {
                    let ModuleExportName::IdentifierName(name) = &specifier.exported else {
                        continue;
                    };
                    let is_type = export.export_kind.is_type() || specifier.export_kind.is_type();
                    let kind = if is_type { "type" } else { "unknown" };
                    let mut tags = tags.clone();
                    tags.extend(self.tags(specifier.span.start));
                    let export = self.add(&name.name, kind, name.span.start, tags);
                    export.is_re_export = true;
                    // It has no name in this file.
                    export.binding.clear();
                }
            }
            Statement::ExportNamedDeclaration(export) => {
                let tags = self.tags(export.span.start);
                for specifier in &export.specifiers {
                    let is_type = export.export_kind.is_type() || specifier.export_kind.is_type();
                    self.read_specifier(specifier, is_type, tags.clone());
                }
            }
            Statement::ExportDeclaration(export) => {
                self.read_declaration(&export.declaration, export.span.start);
            }
            Statement::ExportDefaultDeclaration(export) => self.read_default(export),
            Statement::TSExportAssignment(export) => {
                let tags = self.tags(export.span.start);
                let start = export.expression.span().start;
                let binding = match &export.expression {
                    Expression::Identifier(name) => self.finder.binding_of(name),
                    _ => None,
                };
                self.add("default", "unknown", start, tags).is_re_export = binding.is_some();
                if let Some(binding) = binding {
                    self.finder.assign_export(&binding);
                }
            }
            _ => {}
        }
    }

    fn read_specifier(&mut self, specifier: &ExportSpecifier, is_type: bool, tags: Tags) {
        let exported = specifier.exported.name().to_string();
        let local = specifier.local.name().to_string();
        let binding = match &specifier.local {
            ModuleExportName::IdentifierReference(name) => self.finder.binding_of(name),
            _ => None,
        };
        let kind = if is_type { "type" } else { "unknown" };
        let start = specifier.exported.span().start;
        let export = self.add(&exported, kind, start, tags);
        export.is_re_export = binding.is_some();
        export.binding.clone_from(&local);
        if let Some(binding) = binding {
            self.finder.re_export(&binding, &exported);
        }
        self.specifiers.insert(exported.clone());
        self.locals.entry(local).or_default().push(exported);
    }

    fn read_declaration(&mut self, declaration: &'a Declaration<'a>, start: u32) {
        let tags = self.tags(start);
        match declaration {
            Declaration::VariableDeclaration(declaration) => {
                for declarator in &declaration.declarations {
                    self.read_declarator(declarator, &tags);
                }
            }
            Declaration::FunctionDeclaration(function) => {
                if let Some(id) = &function.id {
                    self.add(&id.name, "function", id.span.start, tags);
                    self.types.start(&id.name, function.return_type.is_some());
                    self.types.visit_function(function, ScopeFlags::Function);
                }
            }
            Declaration::ClassDeclaration(class) => {
                if let Some(id) = &class.id {
                    self.add(&id.name, "class", id.span.start, tags);
                    self.types.start(&id.name, true);
                    self.types.visit_class(class);
                }
            }
            Declaration::TSTypeAliasDeclaration(alias) => {
                self.add(&alias.id.name, "type", alias.id.span.start, tags);
                self.types.start(&alias.id.name, false);
                self.types.visit_ts_type(&alias.type_annotation);
            }
            Declaration::TSInterfaceDeclaration(interface) => {
                self.add(
                    &interface.id.name,
                    "interface",
                    interface.id.span.start,
                    tags,
                );
                self.types.start(&interface.id.name, false);
                self.types.visit_ts_interface_body(&interface.body);
                for parent in &interface.extends {
                    if let TSTypeName::IdentifierReference(name) = &parent.type_name {
                        self.types.add(&name.name);
                    }
                }
            }
            Declaration::TSEnumDeclaration(declaration) => {
                let members = declaration.body.members.iter().map(|member| {
                    let name = match &member.id {
                        TSEnumMemberName::Identifier(name) => name.name.as_str(),
                        // As it's written, with escapes
                        name => {
                            let span = name.span().shrink(1);
                            &self.source[span.start as usize..span.end as usize]
                        }
                    };
                    Found {
                        name: name.to_string(),
                        offset: member.id.span().start,
                        span: member.span,
                        symbol: None,
                    }
                });
                let members = members.collect();
                let id = &declaration.id;
                self.add(&id.name, "enum", id.span.start, tags);
                self.add_members(&id.name, members);
                // `C = A | B`
                let mut names = Names::default();
                for member in &declaration.body.members {
                    names.visit_ts_enum_member(member);
                }
                let mut exports = self.exports.iter_mut();
                let export = exports.find(|export| export.name == id.name.as_str());
                for member in export.into_iter().flat_map(|export| &mut export.members) {
                    member.is_used_in_file |= names.0.contains(&member.name);
                }
            }
            Declaration::TSNamespaceDeclaration(namespace) => {
                let mut members = Vec::new();
                namespace_members(namespace, "", &mut members);
                let id = &namespace.id;
                self.add(&id.name, "namespace", id.span.start, tags);
                self.add_members(&id.name, members);
            }
            _ => {}
        }
    }

    fn add_members(&mut self, export: &str, found: Vec<Found>) {
        let mut members: Vec<Member> = Vec::new();
        for Found {
            name,
            offset,
            span,
            symbol,
        } in found
        {
            let tags = self.tags(span.start);
            if let Some(member) = members.iter_mut().find(|member| member.name == name) {
                member.tags.extend(tags);
                continue;
            }
            let semantic = self.finder.semantic;
            let references = symbol.map(|symbol| semantic.symbol_references(symbol));
            // What it does itself doesn't count.
            let is_outside = |used: Span| used.start < span.start || used.end > span.end;
            let is_used_in_file = references.is_some_and(|mut references| {
                references.any(|used| is_outside(semantic.reference_span(used)))
            });
            members.push(Member {
                name,
                position: self.position(offset),
                tags,
                is_used_in_file,
            });
        }
        let mut exports = self.exports.iter_mut();
        if let Some(export) = exports.find(|found| found.name == export) {
            export.members.extend(members);
        }
    }

    fn read_declarator(&mut self, declarator: &'a VariableDeclarator<'a>, tags: &Tags) {
        let BindingPattern::BindingIdentifier(id) = &declarator.id else {
            for id in pattern_names(&declarator.id) {
                self.add(&id.name, "unknown", id.span.start, tags.clone());
                self.destructured.insert(id.name.to_string());
                if let Some(init) = &declarator.init {
                    self.types.start(&id.name, false);
                    self.types.visit_expression(init);
                }
            }
            return;
        };
        let mut is_re_export = false;
        match &declarator.init {
            Some(Expression::Identifier(name)) => {
                if let Some(binding) = self.finder.binding_of(name) {
                    is_re_export = true;
                    self.finder.re_export(&binding, &id.name);
                } else if !tags.contains("@alias") {
                    let (local, name) = (name.name.to_string(), id.name.to_string());
                    self.aliases.push((local, name, id.span.start));
                }
            }
            Some(Expression::ObjectExpression(object)) => {
                is_re_export = self.read_spreads(object, &id.name);
                if is_re_export {
                    self.finder.exported.push(id.symbol_id());
                }
            }
            _ => {}
        }
        self.add(&id.name, "unknown", id.span.start, tags.clone())
            .is_re_export = is_re_export;
        if let Some(annotation) = &declarator.type_annotation {
            self.types.start(&id.name, true);
            self.types.visit_ts_type_annotation(annotation);
        } else if let Some(init) = &declarator.init {
            self.types.start(&id.name, has_return_type(init));
            self.types.visit_expression(init);
        }
    }

    /// `export const a = { ...imported, b: { ...imported } }`
    fn read_spreads(&mut self, object: &ObjectExpression, path: &str) -> bool {
        let mut has_import = false;
        for property in &object.properties {
            match property {
                ObjectPropertyKind::SpreadProperty(spread) => {
                    if let Expression::Identifier(name) = &spread.argument {
                        if let Some(binding) = self.finder.binding_of(name) {
                            has_import = true;
                            self.finder.spread_export(&binding, path);
                        }
                    }
                }
                ObjectPropertyKind::ObjectProperty(property) => {
                    let name = key_name(&property.key);
                    if let (Expression::ObjectExpression(object), Some(name)) =
                        (&property.value, name)
                    {
                        has_import |= self.read_spreads(object, &format!("{path}.{name}"));
                    }
                }
            }
        }
        has_import
    }

    fn read_default(&mut self, export: &'a ExportDefaultDeclaration<'a>) {
        let tags = self.tags(export.span.start);
        let start = export.declaration.span().start;
        let (mut kind, mut id) = ("unknown", None);
        match &export.declaration {
            ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
                (kind, id) = ("function", function.id.as_ref());
                self.types.start("default", function.return_type.is_some());
                self.types.visit_function(function, ScopeFlags::Function);
            }
            ExportDefaultDeclarationKind::ClassDeclaration(class) => {
                (kind, id) = ("class", class.id.as_ref());
                self.types.start("default", true);
                self.types.visit_class(class);
                if let Some(id) = id {
                    let names = self.locals.entry(id.name.to_string()).or_default();
                    names.push("default".to_string());
                }
            }
            ExportDefaultDeclarationKind::TSInterfaceDeclaration(interface) => {
                (kind, id) = ("interface", Some(&interface.id));
                self.types.start("default", false);
                self.types.visit_ts_interface_body(&interface.body);
            }
            ExportDefaultDeclarationKind::Identifier(name) => {
                let local = name.name.to_string();
                kind = self.kind_of(&local);
                let names = self.locals.entry(local.clone()).or_default();
                names.push("default".to_string());
                if let Some(binding) = self.finder.binding_of(name) {
                    self.finder.re_export(&binding, "default");
                } else if !tags.contains("@alias") {
                    self.aliases.push((local, "default".to_string(), start));
                }
            }
            _ => {}
        }
        let start = id.map_or(start, |id| id.span.start);
        let binding = id.map(|id| id.name.to_string());
        let export = self.add("default", kind, start, tags);
        if let Some(binding) = binding {
            export.binding = binding;
        }
    }

    fn kind_of(&self, local: &str) -> &'static str {
        let Some(symbol) = self
            .finder
            .semantic
            .scoping()
            .get_root_binding(local.into())
        else {
            return "unknown";
        };
        match self.finder.semantic.symbol_declaration(symbol).kind() {
            AstKind::Class(_) => "class",
            AstKind::Function(_) => "function",
            AstKind::VariableDeclarator(_) => "variable",
            AstKind::TSEnumDeclaration(_) => "enum",
            _ => "unknown",
        }
    }

    /// CommonJS: `exports.a = b` and `module.exports = { a }`
    fn read_assignment(&mut self, expression: &'a Expression<'a>) {
        let Expression::AssignmentExpression(assignment) = expression else {
            return;
        };
        let Some(left) = assignment.left.as_member_expression() else {
            return;
        };
        let start = |expression: &Expression| expression.span().start;
        if let Some((name, offset)) = exported_name(&assignment.left) {
            let mut is_re_export = false;
            if let Some(right) = assignment.right.as_member_expression() {
                let specifier = required(right.object().get_inner_expression());
                if let (Some(specifier), Some(member)) = (specifier, member_name(right)) {
                    let uses = vec![Use::re_export(member, name)];
                    self.finder.add(Some(specifier), Kind::Import, uses);
                    is_re_export = true;
                }
            }
            self.add(name, "unknown", offset, Tags::new()).is_re_export = is_re_export;
        } else if is_module_exports(left) {
            let right = &assignment.right;
            let mut spread = |specifier: Option<&str>| {
                if let Some(specifier) = specifier {
                    let uses = vec![Use::re_export(STAR, STAR)];
                    self.finder.add(Some(specifier), Kind::Import, uses);
                }
            };
            let Expression::ObjectExpression(object) = right else {
                let specifier = required(right);
                spread(specifier);
                if specifier.is_none() {
                    self.add("default", "unknown", start(right), Tags::new());
                }
                return;
            };
            let shorthands = object.properties.iter().map(|property| match property {
                ObjectPropertyKind::ObjectProperty(property) if property.shorthand => {
                    Some((key_name(&property.key)?, property.key.span().start))
                }
                _ => None,
            });
            let shorthands: Option<Vec<_>> = shorthands.collect();
            for property in &object.properties {
                if let ObjectPropertyKind::SpreadProperty(property) = property {
                    spread(required(&property.argument));
                }
            }
            match shorthands.filter(|names| !names.is_empty()) {
                Some(names) => {
                    for (name, start) in names {
                        self.add(&name, "unknown", start, Tags::new());
                    }
                }
                None => {
                    self.add("default", "unknown", start(right), Tags::new());
                }
            }
        }
    }

    fn find_duplicates(&mut self) -> Vec<Vec<(String, Position)>> {
        let mut groups: Vec<(String, Vec<(String, Position)>)> = Vec::new();
        for (local, name, offset) in std::mem::take(&mut self.aliases) {
            let mut exports = self.exports.iter();
            let original = exports.find(|export| export.name == local).or_else(|| {
                let locals = self.locals.get(&local);
                let is_default =
                    locals.is_some_and(|names| names.iter().any(|name| name == "default"));
                let mut exports = self.exports.iter();
                exports.find(|export| {
                    export.name == "default" && (export.binding == local || is_default)
                })
            });
            let Some(original) = original else {
                continue;
            };
            if original.is_re_export
                || original.tags.contains("@alias")
                || original.name == name
                || name == "default" && self.specifiers.contains(&local)
            {
                continue;
            }
            let first = (original.name.clone(), original.position);
            let duplicate = (name, self.position(offset));
            match groups.iter_mut().find(|(name, _)| *name == first.0) {
                Some((_, group)) => group.push(duplicate),
                None => groups.push((first.0.clone(), vec![first, duplicate])),
            }
        }
        let groups = groups.into_iter().map(|(_, mut group)| {
            group.sort_by_key(|(_, position)| *position);
            group
        });
        groups.collect()
    }

    /// Follows calls to the functions of the file, as what they return is part
    /// of the type of an export.
    fn follow_types(&mut self) {
        let mut locals = HashMap::new();
        for node in self.finder.semantic.nodes().iter() {
            let name = match node.kind() {
                AstKind::Function(function) if function.is_declaration() => function.id.as_ref(),
                AstKind::Class(class) if class.is_declaration() => class.id.as_ref(),
                AstKind::VariableDeclarator(declarator) => match &declarator.id {
                    BindingPattern::BindingIdentifier(id) => Some(&**id),
                    _ => None,
                },
                _ => None,
            };
            if let Some(name) = name {
                locals.insert(name.name.as_str(), node.kind());
            }
        }
        let mut interfaces = HashMap::new();
        for statement in &self.finder.semantic.nodes().program().body {
            let declaration = match statement {
                Statement::ExportDeclaration(export) => Some(&export.declaration),
                statement => statement.as_declaration(),
            };
            if let Some(Declaration::TSInterfaceDeclaration(interface)) = declaration {
                // Several declarations are merged, which is hard to tell.
                let found = interfaces.entry(interface.id.name.as_str());
                found
                    .and_modify(|found| *found = None)
                    .or_insert(Some(&**interface));
            }
        }
        let mut seen = HashSet::new();
        while let Some(call) = self.types.calls.pop() {
            if !seen.insert(call.clone()) {
                continue;
            }
            let Some(declaration) = locals.get(call.name) else {
                continue;
            };
            self.types.start(&call.export, true);
            let value = match (declaration, call.property) {
                (AstKind::VariableDeclarator(declarator), property) => {
                    let init = declarator.init.as_ref();
                    match property {
                        Some(property) => init.and_then(|init| find_method(init, property)),
                        None => {
                            if let Some(annotation) = &declarator.type_annotation {
                                self.types.visit_ts_type_annotation(annotation);
                                continue;
                            }
                            init
                        }
                    }
                }
                (AstKind::Function(function), None) => {
                    self.types.read_function(function, call.is_called);
                    continue;
                }
                (AstKind::Class(class), None) => {
                    self.types.visit_class(class);
                    continue;
                }
                _ => None,
            };
            if let (Some(Expression::ArrowFunctionExpression(arrow)), true) =
                (value, call.is_called)
            {
                let member = returned_member(arrow).and_then(|(interface, member)| {
                    let found = interfaces.get(interface).copied().flatten()?;
                    Some((interface, find_property(found, member)?))
                });
                if let (Some((interface, annotation)), None) = (member, &arrow.return_type) {
                    self.types.this = Some(interface.to_string());
                    self.types.visit_ts_type_annotation(annotation);
                    continue;
                }
            }
            match value {
                Some(Expression::ArrowFunctionExpression(arrow))
                    if call.is_called && arrow.return_type.is_some() =>
                {
                    if let Some(annotation) = &arrow.return_type {
                        self.types.visit_ts_type_annotation(annotation);
                    }
                }
                Some(Expression::FunctionExpression(function)) => {
                    self.types.read_function(function, call.is_called);
                }
                Some(value) => self.types.visit_expression(value),
                None => {}
            }
        }
        for export in &mut self.exports {
            if let Some(needed_by) = self.types.found.remove(&export.name) {
                export.needed_by = needed_by;
            }
        }
    }

    fn find_uses_in_file(&mut self) {
        let semantic = self.finder.semantic;
        let nodes = semantic.nodes();
        let is_use = |id: &NodeId| {
            !matches!(
                nodes.parent_kind(*id),
                AstKind::ExportSpecifier(_)
                    | AstKind::ExportDefaultDeclaration(_)
                    | AstKind::TSExportAssignment(_)
                    | AstKind::UpdateExpression(_)
            )
        };
        let registered = self.registered();
        for export in &mut self.exports {
            let root = |name: &str| semantic.scoping().get_root_binding(name.into());
            let is_import = |symbol: &SymbolId| self.finder.bindings.contains_key(symbol);
            let uses = |symbol: SymbolId| -> Vec<NodeId> {
                let references = semantic.symbol_references(symbol);
                let references = references.filter(|used| used.is_read() || used.is_type());
                references
                    .map(|used| used.node_id())
                    .filter(is_use)
                    .collect()
            };
            // Only the exported name counts, unless the local one is imported.
            let own = root(&export.name).filter(|symbol| !is_import(symbol));
            let imported = root(&export.binding).filter(is_import);
            let own_uses = own.map(uses).unwrap_or_default();
            export.is_used_in_file =
                !own_uses.is_empty() || imported.map(uses).is_some_and(|uses| !uses.is_empty());
            export.is_named_in_file = self.destructured.contains(&export.name)
                && own_uses
                    .iter()
                    .any(|id| matches!(nodes.parent_kind(*id), AstKind::ExpressionStatement(_)));
            export.is_registered =
                registered.contains(&export.name) || registered.contains(&export.binding);
            for id in own_uses {
                let (mut path, _, _) = self.finder.member_path(id);
                let mut parent = nodes.parent_id(id);
                while let AstKind::TSQualifiedName(name) = nodes.kind(parent) {
                    path.push(name.right.name.to_string());
                    parent = nodes.parent_id(parent);
                }
                for end in 1..=path.len() {
                    let path = path[..end].join(".");
                    let mut members = export.members.iter_mut();
                    if let Some(member) = members.find(|member| member.name == path) {
                        member.is_used_in_file = true;
                    }
                }
            }
        }
    }

    /// The classes in `customElements.define("name", Class)`.
    fn registered(&self) -> HashSet<String> {
        let mut found = HashSet::new();
        let nodes = self.finder.semantic.nodes();
        for node in nodes.iter() {
            let AstKind::CallExpression(call) = node.kind() else {
                continue;
            };
            let Expression::StaticMemberExpression(callee) = &call.callee else {
                continue;
            };
            if callee.property.name != "define" || !self.is_registry(&callee.object) {
                continue;
            }
            match call.arguments.get(1) {
                Some(Argument::Identifier(class)) => {
                    let scoping = self.finder.semantic.scoping();
                    let reference = scoping.get_reference(class.reference_id());
                    let root = scoping.get_root_binding(class.name);
                    if reference.symbol_id() == root {
                        found.insert(class.name.to_string());
                    }
                }
                Some(Argument::ThisExpression(_)) => {
                    let mut kinds = nodes.ancestor_kinds(node.id());
                    if kinds.any(|kind| matches!(kind, AstKind::StaticBlock(_))) {
                        let class = kinds.find_map(|kind| match kind {
                            AstKind::Class(class) => class.id.as_ref(),
                            _ => None,
                        });
                        found.extend(class.map(|id| id.name.to_string()));
                    }
                }
                _ => {}
            }
        }
        found
    }

    fn is_registry(&self, expression: &Expression) -> bool {
        match expression {
            Expression::Identifier(name) => {
                let semantic = self.finder.semantic;
                let reference = semantic.scoping().get_reference(name.reference_id());
                let Some(symbol) = reference.symbol_id() else {
                    return name.name == "customElements";
                };
                let declaration = semantic.symbol_declaration(symbol).kind();
                matches!(declaration, AstKind::VariableDeclarator(declarator)
                    if declarator.init.as_ref().is_some_and(|init| self.is_registry(init)))
            }
            Expression::StaticMemberExpression(member) => member.property.name == "customElements",
            Expression::NewExpression(new) => {
                matches!(&new.callee, Expression::Identifier(name) if name.name == "CustomElementRegistry")
            }
            _ => false,
        }
    }
}

fn is_module_exports(member: &MemberExpression) -> bool {
    member_name(member) == Some("exports")
        && matches!(member.object(), Expression::Identifier(name) if name.name == "module")
}

/// The name in `exports.name = ...` and where it is.
pub fn exported_name<'b>(target: &'b AssignmentTarget) -> Option<(&'b str, u32)> {
    let member = target.as_member_expression()?;
    let object = member.object();
    let is_exports = matches!(object, Expression::Identifier(name) if name.name == "exports")
        || object.as_member_expression().is_some_and(is_module_exports);
    let (span, name) = member.static_property_info().filter(|_| is_exports)?;
    Some((name.as_str()?, span.start))
}

/// The specifier of `require("a")`.
fn required<'b>(expression: &'b Expression) -> Option<&'b str> {
    let Expression::CallExpression(call) = expression else {
        return None;
    };
    let is_require = matches!(&call.callee, Expression::Identifier(name) if name.name == "require");
    is_require
        .then(|| call.arguments.first().and_then(argument_text))
        .flatten()
}

fn has_return_type(expression: &Expression) -> bool {
    match expression {
        Expression::ArrowFunctionExpression(function) => function.return_type.is_some(),
        Expression::FunctionExpression(function) => function.return_type.is_some(),
        _ => false,
    }
}

fn find_method<'a>(object: &'a Expression<'a>, name: &str) -> Option<&'a Expression<'a>> {
    let Expression::ObjectExpression(object) = object else {
        return None;
    };
    object
        .properties
        .iter()
        .find_map(|property| match property {
            ObjectPropertyKind::ObjectProperty(property)
                if key_name(&property.key).as_deref() == Some(name)
                    && property.value.is_function() =>
            {
                Some(&property.value)
            }
            _ => None,
        })
}

/// The type and the member of `(a: Type) => a.member`.
fn returned_member<'a>(arrow: &ArrowFunctionExpression<'a>) -> Option<(&'a str, &'a str)> {
    let ArrowFunctionBody::StaticMemberExpression(member) = &arrow.body else {
        return None;
    };
    let Expression::Identifier(object) = &member.object else {
        return None;
    };
    let mut params = arrow.params.items.iter();
    let param = params.find(|param| {
        matches!(&param.pattern, BindingPattern::BindingIdentifier(id) if id.name == object.name)
    })?;
    match &param.type_annotation.as_ref()?.type_annotation {
        TSType::TSTypeReference(reference) if reference.type_arguments.is_none() => {
            match &reference.type_name {
                TSTypeName::IdentifierReference(name) => {
                    Some((name_of(name), member.property.name.as_str()))
                }
                _ => None,
            }
        }
        _ => None,
    }
}

fn find_property<'b, 'a>(
    interface: &'b TSInterfaceDeclaration<'a>,
    name: &str,
) -> Option<&'b TSTypeAnnotation<'a>> {
    if interface.type_parameters.is_some() {
        return None;
    }
    let mut found = interface
        .body
        .body
        .iter()
        .filter_map(|member| match member {
            TSSignature::TSPropertySignature(property)
                if !property.computed && key_name(&property.key).as_deref() == Some(name) =>
            {
                property.type_annotation.as_deref()
            }
            _ => None,
        });
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

/// The names that a pattern declares, not the ones nested deeper.
fn pattern_names<'b, 'a>(pattern: &'b BindingPattern<'a>) -> Vec<&'b BindingIdentifier<'a>> {
    let name = |pattern: &'b BindingPattern<'a>| match pattern {
        BindingPattern::BindingIdentifier(id) => Some(&**id),
        BindingPattern::AssignmentPattern(pattern) => match &pattern.left {
            BindingPattern::BindingIdentifier(id) => Some(&**id),
            _ => None,
        },
        _ => None,
    };
    match pattern {
        BindingPattern::ObjectPattern(pattern) => {
            let rest = pattern.rest.iter().map(|rest| &rest.argument);
            let values = pattern.properties.iter().map(|property| &property.value);
            values.chain(rest).filter_map(name).collect()
        }
        BindingPattern::ArrayPattern(pattern) => {
            let rest = pattern.rest.iter().map(|rest| &rest.argument);
            pattern
                .elements
                .iter()
                .flatten()
                .chain(rest)
                .filter_map(name)
                .collect()
        }
        _ => Vec::new(),
    }
}

/// A member of an enum or a namespace.
struct Found {
    name: String,
    offset: u32,
    /// The statement it is in.
    span: Span,
    symbol: Option<SymbolId>,
}

fn namespace_members(namespace: &TSNamespaceDeclaration, prefix: &str, members: &mut Vec<Found>) {
    let TSNamespaceDeclarationBody::TSModuleBlock(body) = &namespace.body else {
        return;
    };
    for statement in &body.body {
        let Statement::ExportDeclaration(export) = statement else {
            continue;
        };
        let mut add = |id: &BindingIdentifier| {
            let name = format!("{prefix}{}", id.name);
            members.push(Found {
                name,
                offset: id.span.start,
                span: export.span,
                symbol: Some(id.symbol_id()),
            });
        };
        match &export.declaration {
            Declaration::VariableDeclaration(declaration) => {
                for declarator in &declaration.declarations {
                    if let BindingPattern::BindingIdentifier(id) = &declarator.id {
                        add(id);
                    }
                }
            }
            Declaration::TSNamespaceDeclaration(nested) => {
                namespace_members(nested, &format!("{prefix}{}.", nested.id.name), members);
            }
            declaration => {
                if let Some(id) = declaration.id() {
                    add(id);
                }
            }
        }
    }
}

#[derive(Default)]
struct Names(HashSet<String>);

impl<'a> Visit<'a> for Names {
    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        self.0.insert(name.name.to_string());
    }
}

/// A function of the file that the type of an export depends on.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Call<'a> {
    export: String,
    name: &'a str,
    property: Option<&'a str>,
    is_called: bool,
}

/// Finds the types that the type of an export needs.
#[derive(Default)]
struct Types<'a> {
    /// The exports that need a type, by the name of the type.
    found: HashMap<String, BTreeSet<String>>,
    calls: Vec<Call<'a>>,
    export: String,
    /// Whether what is in a function makes no difference.
    is_signature_only: bool,
    is_in_body: bool,
    /// What `this` is as a type.
    this: Option<String>,
}

impl<'a> Types<'a> {
    fn start(&mut self, export: &str, is_signature_only: bool) {
        self.export = export.to_string();
        self.is_signature_only = is_signature_only;
        self.is_in_body = false;
        self.this = None;
    }

    fn add(&mut self, name: &str) {
        let exports = self.found.entry(name.to_string()).or_default();
        exports.insert(self.export.clone());
    }

    fn read_function(&mut self, function: &'a Function<'a>, is_called: bool) {
        match &function.return_type {
            Some(annotation) if is_called => self.visit_ts_type_annotation(annotation),
            _ => self.visit_function(function, ScopeFlags::Function),
        }
    }

    fn add_call(&mut self, name: &'a str, property: Option<&'a str>, is_called: bool) {
        self.calls.push(Call {
            export: self.export.clone(),
            name,
            property,
            is_called,
        });
    }
}

/// Visits need references that live as long as the program, which `Visit`
/// doesn't give. Names are allocated in the arena, so they can be copied.
fn name_of<'a>(name: &IdentifierReference<'a>) -> &'a str {
    name.name.as_str()
}

impl<'a> Visit<'a> for Types<'a> {
    fn visit_ts_this_type(&mut self, _: &TSThisType) {
        if let Some(name) = self.this.clone() {
            self.add(&name);
        }
    }

    fn visit_ts_type_query(&mut self, query: &TSTypeQuery<'a>) {
        if let TSTypeQueryExprName::IdentifierReference(name) = &query.expr_name {
            self.add(&name.name);
        }
    }

    fn visit_ts_type_reference(&mut self, reference: &TSTypeReference<'a>) {
        if let TSTypeName::IdentifierReference(name) = &reference.type_name {
            self.add(&name.name);
        }
        walk::walk_ts_type_reference(self, reference);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        match &call.callee {
            Expression::Identifier(name) => self.add_call(name_of(name), None, true),
            Expression::StaticMemberExpression(member) => {
                if let Expression::Identifier(object) = &member.object {
                    let property = member.property.name.as_str();
                    self.add_call(name_of(object), Some(property), true);
                }
            }
            _ => {}
        }
        if !self.is_in_body {
            for argument in &call.arguments {
                if let Argument::Identifier(name) = argument {
                    self.add_call(name_of(name), None, false);
                }
            }
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_function_body(&mut self, body: &FunctionBody<'a>) {
        if !self.is_signature_only {
            let is_in_body = std::mem::replace(&mut self.is_in_body, true);
            walk::walk_function_body(self, body);
            self.is_in_body = is_in_body;
        }
    }

    fn visit_block_statement(&mut self, block: &BlockStatement<'a>) {
        if !self.is_signature_only {
            walk::walk_block_statement(self, block);
        }
    }

    fn visit_ts_as_expression(&mut self, expression: &TSAsExpression<'a>) {
        match self.is_in_body {
            true => self.visit_expression(&expression.expression),
            false => walk::walk_ts_as_expression(self, expression),
        }
    }

    fn visit_ts_satisfies_expression(&mut self, expression: &TSSatisfiesExpression<'a>) {
        match self.is_in_body {
            true => self.visit_expression(&expression.expression),
            false => walk::walk_ts_satisfies_expression(self, expression),
        }
    }

    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        match (&declarator.init, self.is_in_body) {
            (Some(init), true) => self.visit_expression(init),
            (None, true) => {}
            _ => walk::walk_variable_declarator(self, declarator),
        }
    }
}
