//! Finds the packages used by a source file.

use std::{fs, io, path::Path, sync::LazyLock};

use regex::Regex;
use serde_json::Value;

use crate::{
    package::{apply_imports, package_name, types_package},
    scan::{self, Detectors, Lang, SyntaxError},
    value::{self, strings},
    vue,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Parser {
    Coffee,
    Es6,
    Es7,
    GraphQl,
    Jsx,
    Sass,
    Storybook,
    Svelte,
    TsConfig,
    TypeScript,
    Vue,
}

impl Parser {
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "coffee" => Self::Coffee,
            "es6" => Self::Es6,
            "es7" => Self::Es7,
            "graphql" => Self::GraphQl,
            "jsx" => Self::Jsx,
            "sass" => Self::Sass,
            "storybook" => Self::Storybook,
            "svelte" => Self::Svelte,
            "tsconfig" => Self::TsConfig,
            "typescript" => Self::TypeScript,
            "vue" => Self::Vue,
            _ => return None,
        })
    }

    /// Whether it only finds packages that the text of the file names.
    pub fn is_code(self) -> bool {
        matches!(
            self,
            Self::Es6 | Self::Es7 | Self::Jsx | Self::TypeScript | Self::Vue
        )
    }

    /// The parsers depcheck uses for a file unless told otherwise.
    pub fn defaults_for(path: &Path) -> Vec<Self> {
        let name = path.file_name().and_then(|name| name.to_str());
        let Some(name) = name else {
            return Vec::new();
        };
        let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
        let mut parsers = Vec::new();
        parsers.extend(match extension {
            "js" | "mjs" | "cjs" | "jsx" => Some(Self::Jsx),
            "coffee" | "litcoffee" => Some(Self::Coffee),
            "md" if name.ends_with(".coffee.md") => Some(Self::Coffee),
            "graphql" => Some(Self::GraphQl),
            "json" if name.starts_with("tsconfig") => Some(Self::TsConfig),
            "ts" | "tsx" | "mts" | "cts" => Some(Self::TypeScript),
            "sass" | "scss" => Some(Self::Sass),
            "vue" => Some(Self::Vue),
            "svelte" => Some(Self::Svelte),
            _ => None,
        });
        let is_storybook = name == "main.js"
            && path
                .parent()
                .is_some_and(|parent| parent.ends_with(".storybook"));
        if is_storybook {
            parsers.push(Self::Storybook);
        }
        parsers
    }
}

pub struct Context<'a> {
    /// The declared dependencies.
    pub deps: &'a [String],
    pub detectors: &'a Detectors,
    /// The `imports` of `package.json`.
    pub imports: &'a Value,
}

impl Context<'_> {
    pub fn has_dep(&self, name: &str) -> bool {
        self.deps.iter().any(|dep| dep == name)
    }
}

#[derive(Default)]
pub struct Parsed {
    /// Names of packages.
    pub found: Vec<String>,
    /// Why the file is invalid, if it is.
    pub error: Option<String>,
}

pub fn parse_file(path: &Path, parser: Parser, context: &Context) -> Parsed {
    let source = match fs::read(path) {
        Ok(source) => source,
        Err(error) => {
            return Parsed {
                error: Some(describe_io_error(&error, "open", path)),
                ..Parsed::default()
            }
        }
    };
    let source = String::from_utf8_lossy(&source);
    let mut parsed = Parsed::default();
    match parser {
        Parser::Es6 | Parser::Es7 => parsed.scan(path, &source, Lang::Js, context),
        Parser::Jsx => parsed.scan(path, &source, Lang::Jsx, context),
        Parser::TypeScript => {
            parsed.scan(path, &source, Lang::TypeScript, context);
            // Importing `a` also uses `@types/a`, if that is declared.
            let types = parsed.found.iter().map(|name| types_package(name));
            let types: Vec<_> = types.filter(|types| context.has_dep(types)).collect();
            parsed.found.extend(types);
        }
        // Every script is parsed as TypeScript, whatever its `lang`.
        Parser::Vue => {
            let scripts = vue::extract_scripts(&source);
            parsed.scan(path, &scripts, Lang::TypeScript, context);
        }
        Parser::Svelte => {
            // Compiled components import Svelte's runtime.
            parsed.found.push("svelte".to_string());
            for script in svelte_scripts(&source) {
                parsed.scan(path, script, Lang::TypeScript, context);
            }
        }
        Parser::Coffee => parsed.found = parse_coffee(&source),
        Parser::GraphQl => parsed.found = parse_graphql(&source),
        Parser::Sass => parsed.found = parse_sass(path, &source),
        Parser::TsConfig => match json5::from_str::<Value>(source.trim_start_matches('\u{feff}')) {
            Ok(config) => parsed.found = parse_tsconfig(&config, context),
            Err(error) => {
                parsed.error = Some(format!("SyntaxError: {error}\n    at {}", path.display()));
            }
        },
        Parser::Storybook => match value::parse_module(path, &source) {
            Some(config) => parsed.found = parse_storybook(&config),
            None => {
                parsed.error = Some(format!(
                    "Error: Cannot read the configuration\n    at {}",
                    path.display()
                ));
            }
        },
    }
    parsed
}

impl Parsed {
    fn scan(&mut self, path: &Path, source: &str, lang: Lang, context: &Context) {
        let has_types = |name: &str| context.has_dep(name);
        let to_packages = |specifiers: Vec<String>| -> Vec<String> {
            specifiers
                .iter()
                .flat_map(|specifier| apply_imports(context.imports, specifier))
                .filter_map(|specifier| package_name(&specifier))
                .collect()
        };
        match scan::scan(source, lang, context.detectors, &has_types) {
            Ok(specifiers) => self.found.extend(to_packages(specifiers)),
            Err(error) => {
                self.error = Some(describe_syntax_error(path, source, &error));
                // The project chose a parser that is stricter than the default.
                if lang == Lang::Js {
                    return;
                }
                // Finding text can be wrong. Let it show that a dependency is
                // used, but not that one is missing.
                let packages = to_packages(scan::scan_text(source)).into_iter();
                self.found
                    .extend(packages.filter(|name| context.has_dep(name)));
            }
        }
    }
}

/// Like the errors of Node.js.
pub fn describe_io_error(error: &io::Error, operation: &str, path: &Path) -> String {
    let (code, message) = match error.kind() {
        io::ErrorKind::PermissionDenied => ("EACCES", "permission denied".to_string()),
        io::ErrorKind::NotFound => ("ENOENT", "no such file or directory".to_string()),
        _ => ("EIO", error.to_string()),
    };
    format!("Error: {code}: {message}, {operation} '{}'", path.display())
}

fn describe_syntax_error(path: &Path, source: &str, error: &SyntaxError) -> String {
    let before = &source.as_bytes()[..error.offset.min(source.len())];
    let line = before.iter().filter(|byte| **byte == b'\n').count() + 1;
    let column = before
        .iter()
        .rev()
        .take_while(|byte| **byte != b'\n')
        .count()
        + 1;
    let message = error.message.trim_end_matches('.');
    // Word it like Babel.
    let message = match message.strip_prefix("Expected ") {
        Some(expected) => format!("Unexpected token, expected {expected}"),
        None => message.to_string(),
    };
    format!(
        "SyntaxError: {message} ({line}:{})\n    at {}:{line}:{column}",
        column - 1,
        path.display()
    )
}

fn svelte_scripts(source: &str) -> Vec<&str> {
    static SCRIPT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?s)<!--.*?-->|<script(?:\s(?:[^>"']|"[^"]*"|'[^']*')*)?>(.*?)</script\s*>"#)
            .unwrap()
    });
    SCRIPT
        .captures_iter(source)
        .filter_map(|script| script.get(1))
        .map(|script| script.as_str())
        .collect()
}

fn parse_coffee(source: &str) -> Vec<String> {
    // From `deps-regex`, which depcheck uses for CoffeeScript.
    static REQUIRE: LazyLock<Regex> = LazyLock::new(|| {
        let name = r"\s*(?:[\w${},\s*]+)\s*";
        let dep = r#"\s*['"`]([^'"`]+)['"`]\s*"#;
        Regex::new(&format!(
            r"(?:(?:var|const|let){name}=\s*)?require\({dep}\);?|(?:{name}=\s*)?require{dep};?|grunt(?:.tasks)?.loadNpmTasks\({dep}\);?"
        ))
        .unwrap()
    });
    // depcheck takes these as they are, paths included.
    REQUIRE
        .captures_iter(source)
        .filter_map(|require| require.iter().skip(1).flatten().next())
        .map(|dep| dep.as_str().to_string())
        .collect()
}

/// Imports are comments at the top of the file: `#import "a/b.graphql"`.
fn parse_graphql(source: &str) -> Vec<String> {
    source
        .lines()
        .take_while(|line| line.is_empty() || line.starts_with('#'))
        .filter_map(|line| line.strip_prefix("#import ")?.split(' ').next())
        .filter_map(|file| {
            let quote = file.chars().next().filter(|c| matches!(c, '"' | '\''))?;
            package_name(file.strip_prefix(quote)?.strip_suffix(quote)?)
        })
        .collect()
}

fn parse_sass(path: &Path, source: &str) -> Vec<String> {
    static IMPORT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"@(?:use|import|forward)\s+['"]([^'"]+)['"]"#).unwrap());
    static NODE_MODULES: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^~|^(?:\.[\\/])?node_modules[\\/]").unwrap());

    IMPORT
        .captures_iter(source)
        .filter_map(|import| import.get(1))
        .map(|import| match import.as_str() {
            import if import.starts_with("sass:") => "sass".into(),
            import => NODE_MODULES.replace(import, ""),
        })
        .filter(|import| !is_sass_file(path, import))
        .filter_map(|import| package_name(&import))
        .collect()
}

/// Whether the import is a relative path. Sass lets those leave out `./`, the
/// extension, and the `_` of partials.
fn is_sass_file(path: &Path, import: &str) -> bool {
    if import.starts_with("./") || import.starts_with("../") {
        return true;
    }
    let mut file = path.with_file_name("").join(import);
    if file.extension().is_none() {
        if let Some(extension) = path.extension() {
            file.set_extension(extension);
        }
    }
    let Some(name) = file.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    file.exists() || file.with_file_name(format!("_{name}")).exists()
}

fn parse_tsconfig(config: &Value, context: &Context) -> Vec<String> {
    let options = config.get("compilerOptions");
    let option = |name| options.and_then(|options| options.get(name));
    let mut found = Vec::new();

    for name in strings(option("types")) {
        let types = format!("@types/{name}");
        let is_package = context.has_dep(name) || name.contains(['@', '/']);
        if is_package && !context.has_dep(&types) {
            found.push(name.to_string());
        } else {
            found.push(types);
        }
    }
    found.extend(strings(config.get("extends")).into_iter().map(String::from));
    if let Some(Value::Array(plugins)) = option("plugins") {
        let names = plugins
            .iter()
            .filter_map(|plugin| plugin.get("name")?.as_str());
        found.extend(names.map(String::from));
    }

    found.iter().filter_map(|name| package_name(name)).collect()
}

fn parse_storybook(config: &Value) -> Vec<String> {
    let mut found = Vec::new();
    // Newer versions allow `{ name, options }` in place of a name.
    let name = |value: &Value| {
        let name = value.get("name").unwrap_or(value);
        name.as_str().map(String::from)
    };
    found.extend(config.get("framework").and_then(name));
    if let Some(Value::Array(addons)) = config.get("addons") {
        let addons = addons.iter().filter_map(name);
        found.extend(addons.filter_map(|addon| package_name(&addon)));
    }
    match config
        .get("core")
        .and_then(|core| name(core.get("builder")?))
    {
        Some(builder) if builder == "webpack5" => {
            found.push("@storybook/builder-webpack5".to_string());
            found.push("@storybook/manager-webpack5".to_string());
        }
        builder => found.extend(builder.and_then(|builder| package_name(&builder))),
    }
    if config
        .get("typescript")
        .is_some_and(|value| *value != false)
    {
        found.push("typescript".to_string());
    }
    found
}
