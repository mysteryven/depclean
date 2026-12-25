//! What comments say: imports in JSDoc and other notes for tools, and tags.

use std::{collections::BTreeSet, sync::LazyLock};

use oxc_ast::Comment;
use oxc_span::SourceType;
use regex::Regex;

use super::imports::{Import, Kind, Use};

pub type Tags = BTreeSet<String>;

pub fn find_imports(source: &str, comments: &[Comment], start: u32) -> Vec<Import> {
    static IMPORT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"\bimport\(\s*['"]([^'"]+)['"]\s*\)(?:\.(\w+))?"#).unwrap());
    static IMPORT_TAG: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?m)^[\s*]*@import(\s[^'"@]*['"][^'"]+['"])"#).unwrap());
    static JSX: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"@jsxImportSource\s+(\S+)").unwrap());
    static REFERENCE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"^/\s*<reference\s+(?:types|path)\s*=\s*['"](.+?)['"][^/]*/>"#).unwrap()
    });
    static ENVIRONMENT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"@(?:vitest|jest)-environment\s+(\.[\w./-]+)").unwrap());

    let mut found = Vec::new();
    let mut add = |specifier: &str, kind: Kind, uses: Vec<Use>| {
        found.push(Import {
            specifier: specifier.to_string(),
            kind,
            uses,
        });
    };
    for comment in comments {
        let span = comment.content_span();
        let text = &source[span.start as usize..span.end as usize];
        if comment.is_block() {
            for found in IMPORT.captures_iter(text) {
                let name = found.get(2).map(|name| Use::named(name.as_str()));
                add(&found[1], Kind::Import, name.into_iter().collect());
            }
            for found in IMPORT_TAG.captures_iter(text) {
                static STARS: LazyLock<Regex> =
                    LazyLock::new(|| Regex::new(r"\n[ \t]*\*").unwrap());
                let source = format!("import {}", STARS.replace_all(&found[1], "\n"));
                for mut import in super::imports::find_in(&source, SourceType::ts()) {
                    for item in &mut import.uses {
                        if matches!(item, Use::Namespace(_)) {
                            *item = Use::opaque();
                        }
                    }
                    add(&import.specifier, Kind::Import, import.uses);
                }
            }
        }
        for found in JSX.captures_iter(text) {
            add(&found[1], Kind::Import, Vec::new());
        }
        if comment.span.end <= start {
            for found in ENVIRONMENT.captures_iter(text) {
                add(&found[1], Kind::Entry, Vec::new());
            }
            if let Some(found) = REFERENCE.captures(text).filter(|_| comment.is_line()) {
                add(&found[1], Kind::Import, Vec::new());
            }
        }
    }
    found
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
