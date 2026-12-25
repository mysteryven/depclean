//! What comments say: imports in JSDoc and other notes for tools, and tags.

use std::{collections::BTreeSet, sync::LazyLock};

use oxc_ast::Comment;
use regex::Regex;

use super::imports::{Finder, Kind, Use};

pub type Tags = BTreeSet<String>;

/// Adds what comments refer to. `start` is where the code begins.
pub fn find_imports(finder: &mut Finder, start: u32) {
    static IMPORT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"\bimport\(\s*['"]([^'"]+)['"]\s*\)(?:\.(\w+))?"#).unwrap());
    static IMPORT_TAG: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?m)^[\s*]*(@import)(\s[^'"@]*['"][^'"]+['"])"#).unwrap());
    static STARS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n[ \t]*\*").unwrap());
    static JSX: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"@jsxImportSource\s+(\S+)").unwrap());
    static REFERENCE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"^/\s*<reference\s+(types|path)\s*=\s*['"](.+?)['"][^/]*/>"#).unwrap()
    });
    static ENVIRONMENT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"@(vitest|jest)-environment\s+([@\w./-]+)").unwrap());

    let semantic = finder.semantic;
    let source = semantic.source_text();
    for comment in semantic.comments() {
        let span = comment.content_span();
        let text = &source[span.start as usize..span.end as usize];
        // This counts from the start of the text, but adds the start of the comment.
        let offset = |found: usize| comment.span.start + u32::try_from(found).unwrap_or_default();
        let mut add = |specifier: &str,
                       at: usize,
                       kind: Kind,
                       uses: Vec<Use>,
                       is_code: bool,
                       is_optional: bool| {
            let index = finder.add(Some(specifier), offset(at), kind, uses);
            finder.imports[index].is_type_only = !is_code;
            finder.imports[index].is_optional = is_optional;
        };
        if comment.is_block() {
            for found in IMPORT.captures_iter(text) {
                let start = found.get(0).map_or(0, |found| found.start());
                if is_in_type(&text[..start]) {
                    let name = found.get(2).map(|name| Use::named(name.as_str()));
                    add(
                        &found[1],
                        start,
                        Kind::Import,
                        name.into_iter().collect(),
                        false,
                        false,
                    );
                }
            }
            for found in IMPORT_TAG.captures_iter(text) {
                let start = found.get(1).map_or(0, |found| found.start());
                let source = format!("import {}", STARS.replace_all(&found[2], "\n"));
                for mut import in super::imports::find_in(&source) {
                    for item in &mut import.uses {
                        if matches!(item, Use::Namespace(_)) {
                            *item = Use::opaque();
                        }
                    }
                    add(
                        &import.specifier,
                        start,
                        Kind::Import,
                        import.uses,
                        false,
                        false,
                    );
                }
            }
        }
        if let Some(found) = JSX.captures(text) {
            add(&found[1], 0, Kind::Import, Vec::new(), false, false);
        }
        if comment.span.end > start {
            continue;
        }
        for found in ENVIRONMENT.captures_iter(text) {
            let start = found.get(0).map_or(0, |found| found.start());
            let (name, kind) = match (&found[1], &found[2]) {
                (_, "node") => continue,
                (_, path) if path.starts_with(['.', '/']) => (path, Kind::Entry),
                ("jest", "jsdom") => ("jest-environment-jsdom", Kind::Import),
                ("vitest", "edge-runtime") => ("@edge-runtime/vm", Kind::Import),
                (_, name) => (name, Kind::Import),
            };
            add(name, start, kind, Vec::new(), true, false);
        }
        if let Some(found) = REFERENCE.captures(text).filter(|_| comment.is_line()) {
            add(
                &found[2],
                0,
                Kind::Import,
                Vec::new(),
                false,
                &found[1] == "path",
            );
        }
    }
}

/// Whether the text ends in the braces of a tag with a type, such as `@param {`.
fn is_in_type(text: &str) -> bool {
    static TAG: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"@(?:type|typedef|callback|param|arg|argument|property|prop|returns?|yields?|throws?",
            r"|exception|this|extends|augments|implements|enum|template|satisfies|const|constant",
            r"|member|var|namespace|module)\b"
        ))
        .unwrap()
    });
    let mut depth = 0;
    for (index, char) in text.char_indices().rev() {
        match char {
            '}' => depth += 1,
            '{' if depth > 0 => depth -= 1,
            '{' => {
                let line = text[..index].rsplit('\n').next().unwrap_or_default();
                if TAG.is_match(line) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// The tags in the comments right before a position, such as `@public`.
pub fn find_tags(source: &str, comments: &[Comment], start: u32) -> Tags {
    let mut tags = Tags::new();
    let mut start = start as usize;
    let before = comments.partition_point(|comment| comment.span.end as usize <= start);
    for comment in comments[..before].iter().rev() {
        let (from, end) = (comment.span.start as usize, comment.span.end as usize);
        if !source[end..start].trim().is_empty() {
            break;
        }
        start = from;
        let line = source[..from].trim_end_matches([' ', '\t']);
        if comment.is_line() && !line.is_empty() && !line.ends_with('\n') {
            // It is about the code in front of it.
            continue;
        }
        let texts = source[from..end].split('@').skip(1);
        for text in texts {
            let is_name = |char: char| char.is_ascii_alphanumeric() || char == '_';
            let end = text.find(|char| !is_name(char)).unwrap_or(text.len());
            if end > 0 {
                tags.insert(format!("@{}", &text[..end]));
            }
        }
    }
    tags
}
