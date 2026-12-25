//! Finds what stylesheets refer to: SCSS, Less, Stylus and CSS for Tailwind.

use std::sync::LazyLock;

use regex::{Captures, Regex};

use super::markup::{style_language, styles};

/// Strings and block comments, which can have something in them that looks like
/// an import.
const SKIPPED: &str = concat!(
    r#""(?:\\(?:\r\n|.|\z)|[^"\\\r\n\f])*(?:"|[\r\n\f]|\z)"#,
    r"|'(?:\\(?:\r\n|.|\z)|[^'\\\r\n\f])*(?:'|[\r\n\f]|\z)",
    r"|/\*.*?(?:\*/|\z)"
);
const LINE_COMMENT: &str = r"//[^\r\n]*";
const URL: &str = r#"url\(\s*(?:["']([^"'\r\n]*)["']|([^'")\s]+))\s*\)"#;

fn matcher(alternatives: &[&str]) -> Regex {
    Regex::new(&format!("(?s){SKIPPED}|{}", alternatives.join("|"))).unwrap()
}

/// Collects imports of what the matches name.
#[derive(Default)]
struct Imports(Vec<String>);

impl Imports {
    fn add(&mut self, specifier: &str) {
        let index = self.0.len();
        self.0.push(format!("import _${index} from '{specifier}';"));
    }

    /// Adds a stylesheet of a package, or else the files it can stand for.
    fn add_sheet(&mut self, specifier: &str, candidates: fn(&str, &str) -> Vec<String>) {
        if let Some(package) = tilde_package(specifier) {
            self.add(package);
        } else if is_scoped(specifier) {
            self.add(specifier);
        } else {
            let specifier = to_relative(specifier.trim_end_matches('/'));
            let (dir, name) = specifier.rsplit_once('/').unwrap_or((".", &specifier));
            for candidate in candidates(dir, name) {
                self.add(&candidate);
            }
        }
    }

    fn add_url(&mut self, url: &str) {
        let is_static = !url.starts_with(['/', '#']) && !url.contains(['$', '(']);
        if !is_static || url.contains("#{") || has_scheme(url) {
            return;
        }
        let path = url.split(['?', '#']).next().unwrap_or_default();
        if !path.is_empty() {
            match is_scoped(path) {
                true => self.add(path),
                false => self.add(&to_relative(path)),
            }
        }
    }

    fn finish(self) -> String {
        self.0.join("\n")
    }
}

/// `@scope/package`, and not the alias `@/`.
fn is_scoped(specifier: &str) -> bool {
    specifier.starts_with('@') && !specifier.starts_with("@/")
}

/// The package in `~package`, unless it's the alias `~/`.
fn tilde_package(specifier: &str) -> Option<&str> {
    let package = specifier.strip_prefix('~')?;
    (!package.starts_with('/')).then_some(package)
}

/// Without a `./`, it's still about the same directory.
fn to_relative(specifier: &str) -> String {
    let is_alias = specifier.starts_with("@/") || specifier.starts_with(['~', '#']);
    match specifier.starts_with('.') || is_alias {
        true => specifier.to_string(),
        false => format!("./{specifier}"),
    }
}

fn has_scheme(url: &str) -> bool {
    let scheme = url.split_once(':').map_or("", |(scheme, _)| scheme);
    let is_part = |char: char| char.is_ascii_alphanumeric() || "+.-".contains(char);
    scheme.starts_with(|char: char| char.is_ascii_alphabetic()) && scheme.chars().all(is_part)
}

fn first<'t>(found: &Captures<'t>, groups: &[usize]) -> Option<&'t str> {
    let mut groups = groups.iter().filter_map(|index| found.get(*index));
    groups.next().map(|group| group.as_str())
}

pub fn scss(text: &str) -> String {
    static MATCHER: LazyLock<Regex> = LazyLock::new(|| {
        let rule = r"@(?:use|import|forward)\s+";
        let call = r"@include\s+(?:[\w-]+\.)?load-css\(\s*";
        let url = r#"['"](pkg:)?([^'"]+)['"](\s*\+)?"#;
        matcher(&[LINE_COMMENT, &format!("(?:{rule}|{call}){url}"), URL])
    });
    let is_known = |specifier: &&str| {
        !(specifier.starts_with("//") || specifier.contains("#{") || has_scheme(specifier))
    };
    let mut imports = Imports::default();
    let mut at = 0;
    while let Some(found) = MATCHER.captures_at(text, at) {
        let whole = found.get(0).unwrap();
        at = whole.end();
        if let Some(url) = first(&found, &[4, 5]) {
            imports.add_url(url);
        } else if found.get(3).is_some() {
            // The rest of the name is only known when it runs.
            at = whole.start() + 1;
        } else if let Some(specifier) = first(&found, &[2]).filter(is_known) {
            match found.get(1) {
                Some(_) => imports.add(tilde_package(specifier).unwrap_or(specifier)),
                None => imports.add_sheet(specifier, scss_files),
            }
        }
    }
    imports.finish()
}

fn scss_files(dir: &str, name: &str) -> Vec<String> {
    let is_file = [".scss", ".sass", ".css"]
        .iter()
        .any(|end| name.ends_with(end));
    let names = match is_file {
        true => vec![name.to_string()],
        false => vec![format!("{name}.scss"), format!("{name}.sass")],
    };
    let mut files = Vec::new();
    for file in names {
        files.push(format!("{dir}/{file}"));
        if !name.starts_with('_') {
            files.push(format!("{dir}/_{file}"));
        }
    }
    if !is_file {
        for extension in ["scss", "sass"] {
            files.extend(
                ["_index", "index"].map(|index| format!("{dir}/{name}/{index}.{extension}")),
            );
        }
    }
    files
}

pub fn less(text: &str) -> String {
    static MATCHER: LazyLock<Regex> = LazyLock::new(|| {
        let options = r"@import\s+(?:\([^)]*\)\s+)?";
        let url = r#"(?:url\(\s*['"]?([^'")\s]+)['"]?\s*\)|['"]([^'"]+)['"])"#;
        matcher(&[LINE_COMMENT, &format!("{options}{url}")])
    });
    let mut imports = Imports::default();
    for found in MATCHER.captures_iter(text) {
        let Some(specifier) = first(&found, &[1, 2]) else {
            continue;
        };
        let external = ["//", "http://", "https://"];
        if !external.iter().any(|start| specifier.starts_with(start)) {
            imports.add_sheet(specifier, |dir, name| {
                let is_file = name.ends_with(".less") || name.ends_with(".css");
                let end = if is_file { "" } else { ".less" };
                vec![format!("{dir}/{name}{end}")]
            });
        }
    }
    imports.finish()
}

pub fn stylus(text: &str) -> String {
    static MATCHER: LazyLock<Regex> =
        LazyLock::new(|| matcher(&[LINE_COMMENT, r#"@(?:import|require)\s+['"]([^'"]+)['"]"#]));
    let mut imports = Imports::default();
    for found in MATCHER.captures_iter(text) {
        let specifier = first(&found, &[1]).filter(|specifier| !specifier.contains('*'));
        if let Some(specifier) = specifier {
            imports.add_sheet(specifier, |dir, name| {
                let mut extensions = [".styl", ".stylus", ".css"].iter();
                match extensions.any(|end| name.ends_with(end)) {
                    true => vec![format!("{dir}/{name}")],
                    false => ["", "/index"]
                        .map(|end| format!("{dir}/{name}{end}.styl"))
                        .to_vec(),
                }
            });
        }
    }
    imports.finish()
}

pub fn tailwind(text: &str) -> String {
    static MATCHER: LazyLock<Regex> = LazyLock::new(|| {
        let name = r#"(?:import|config|plugin|reference)\s+['"]([^'"]+)['"]"#;
        let url = r#"import\s+url\(\s*(?:['"]([^'"]+)['"]|([^'")\s]+))\s*\)"#;
        let directive = format!(r"@(?:{name}|{url})(?:\s*\{{|[^;]*;)");
        matcher(&[&directive, URL])
    });
    let mut imports = Imports::default();
    for found in MATCHER.captures_iter(text) {
        let is_local = |url: &&str| !url.starts_with("//") && !has_scheme(url);
        if let Some(url) = first(&found, &[4, 5]) {
            imports.add_url(url);
        } else if let Some(name) = first(&found, &[1]) {
            imports.add(name);
        } else if let Some(url) = first(&found, &[2, 3]).filter(is_local) {
            imports.add(url);
        }
    }
    imports.finish()
}

/// What the styles in markup refer to, if they aren't plain CSS.
pub fn in_markup(text: &str) -> String {
    let mut sources = [(); 3].map(|()| Vec::new());
    for (attributes, body) in styles(text) {
        let index = match style_language(attributes).as_deref() {
            Some("scss" | "sass") => 0,
            Some("less") => 1,
            Some("styl" | "stylus") => 2,
            _ => continue,
        };
        sources[index].push(body);
    }
    let [scss_source, less_source, stylus_source] = sources.map(|bodies| bodies.join("\n"));
    let parts = [
        scss(&scss_source),
        less(&less_source),
        stylus(&stylus_source),
    ];
    super::markup::join_parts(parts, "\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The specifiers of the imports.
    fn names(compiled: &str) -> Vec<&str> {
        let names = compiled.lines().enumerate().map(|(index, line)| {
            let name = line
                .strip_prefix(&format!("import _${index} from '"))
                .unwrap();
            name.strip_suffix("';").unwrap()
        });
        names.collect()
    }

    #[test]
    fn finds_scss_files() {
        let files = [
            "./a.scss",
            "./_a.scss",
            "./a.sass",
            "./_a.sass",
            "./a/_index.scss",
            "./a/index.scss",
            "./a/_index.sass",
            "./a/index.sass",
        ];
        assert_eq!(names(&scss("@use 'sass:math'; @use 'a/';")), files);
        assert_eq!(
            names(&scss("@import './_reset.css', 'b'; @use \"./style.css\";")),
            ["./_reset.css", "./style.css", "./_style.css"]
        );
        assert_eq!(
            names(&scss(
                "@use 'pkg:a'; @use '~b/c'; @use '@d/e'; @use '@/f.css';"
            )),
            ["a", "b/c", "@d/e", "@/f.css", "@/_f.css"]
        );
        assert!(scss("@import 'https://a.b/c'; @import '//a.b/c';").is_empty());
    }

    #[test]
    fn finds_loaded_scss() {
        let source = "@include meta.load-css(\n  'pkg:a/b',\n  $with: ('c': true)\n);
@include load-css('pkg:@d/e');
@include meta.load-css($theme-path);
@include meta.load-css('themes/#{$theme}');
@include meta.load-css('themes/' + $theme);
@include not-load-css('f');";
        assert_eq!(names(&scss(source)), ["a/b", "@d/e"]);
    }

    #[test]
    fn finds_urls() {
        let source = "a { b: url(\"./a.jpg?v=1#b\") url('../b.jpg') url( c/d.jpg ) url(\"@a/b/c.woff2\"); }
a { b: url(\"https://a.b/c.jpg\") url('data:a,<svg></svg>') url(//a.b/c.jpg) url(\"/a.jpg\"); }
a { b: url(\"#a\") url(\"\") url(var(--a)) url(\"./new\nline.jpg\"); content: 'url(\"./a.jpg\")'; }";
        let expected = ["./a.jpg", "../b.jpg", "./c/d.jpg", "@a/b/c.woff2"];
        assert_eq!(names(&scss(source)), expected);
        assert_eq!(names(&tailwind(source)), expected);
        assert!(scss("a { b: url($a) url(\"./#{$a}.jpg\"); }").is_empty());
    }

    #[test]
    fn finds_less_and_stylus_files() {
        assert_eq!(
            names(&less(
                "@import (reference) 'a'; @import url(b.css); @import '~c/d';"
            )),
            ["./a.less", "./b.css", "c/d"]
        );
        assert_eq!(
            names(&stylus(
                "@require 'a'\n@import '~b'\n@import 'c/*'\n@import 'd.css'"
            )),
            ["./a.styl", "./a/index.styl", "b", "./d.css"]
        );
    }

    #[test]
    fn finds_tailwind_directives() {
        let source = "@import url(\"./a.css\");
@import url(./b.css);
@import url(//a.b/c.css);
@import \"tailwindcss\" source(\"./{app,ui}\");
@config \"./tailwind.config.ts\";
@plugin \"@tailwindcss/forms\" { strategy: \"class\" }
@import \"./c.css\" /* { url(./ghost.svg) } */;
@plugin \"./plugin.ts\" {}";
        let expected = [
            "./a.css",
            "./b.css",
            "tailwindcss",
            "./tailwind.config.ts",
            "@tailwindcss/forms",
            "./c.css",
            "./plugin.ts",
        ];
        assert_eq!(names(&tailwind(source)), expected);
    }

    #[test]
    fn skips_comments_and_strings() {
        type Case = (fn(&str) -> String, fn(&str) -> String, &'static str);
        let cases: [Case; 4] = [
            (
                scss,
                |name| format!("@use \"pkg:{name}\";"),
                "real/*variant*/",
            ),
            (
                less,
                |name| format!("@import \"~{name}\";"),
                "real/*variant*/",
            ),
            (stylus, |name| format!("@require \"~{name}\""), "real"),
            (
                tailwind,
                |name| format!("@plugin \"{name}\";"),
                "real/*variant*/",
            ),
        ];
        for (compile, directive, real) in cases {
            let [quoted, used, other] = ["quoted", real, "other"].map(directive);
            let source = format!(
                ".a {{ content: '{quoted}'; }}
.b {{ content: \"prefix \\\" @import 'escaped';\"; }}
.c {{ content: \"/*\"; }}
{used}
.d {{ content: \"*/\"; }}
@im/* gap */port \"~joined\";
/* {other} */
/* {other}"
            );
            assert_eq!(names(&compile(&source)), [real]);
        }
        let source =
            "// @use 'pkg:a';\n.b { c: url(//d.e/f.png); }\n@use 'pkg:g'; // @use 'pkg:h';";
        assert_eq!(names(&scss(source)), ["g"]);
    }
}
