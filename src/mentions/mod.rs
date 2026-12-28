//! Finds declared packages that the project names outside of its imports: in
//! configuration files, scripts, CI and styles. This doesn't need to know each
//! tool, so it also works for new ones.
//!
//! A mention only shows that a declared package is used. It never makes a
//! package count as missing.

use std::{path::Path, sync::LazyLock};

use regex::Regex;
use serde_json::Value;

use crate::{package::package_name, scan, value};

mod companions;
mod files;
mod literals;
mod names;

pub use companions::{add_companions, companions_of};
pub use files::{languages_of, Kind};
pub use names::Index;
use names::Names;

/// The parts of `package.json` that describe the project itself.
const DESCRIPTIVE: &[&str] = &[
    "author",
    "bin",
    "browser",
    "bugs",
    "bundleDependencies",
    "bundledDependencies",
    "catalog",
    "catalogs",
    "contributors",
    "depcheck",
    "depclean",
    "dependencies",
    "dependenciesMeta",
    "description",
    "devDependencies",
    "engines",
    "exports",
    "files",
    "homepage",
    "imports",
    "keywords",
    "knip",
    "license",
    "main",
    "module",
    "name",
    "optionalDependencies",
    "overrides",
    "packageManager",
    "peerDependencies",
    "peerDependenciesMeta",
    "pnpm",
    "publishConfig",
    "repository",
    "resolutions",
    "scripts",
    "trustedDependencies",
    "types",
    "typings",
    "version",
    "workspaces",
];

/// Finds packages that strings in any code name. Names without a `-`, `/` or
/// `.` may be ordinary words, so those only count with the path of a file.
pub fn find_in_code(source: &str, deps: &[String]) -> Vec<String> {
    // `\b` for Unicode is slow in text outside of ASCII, so these are for ASCII.
    static VIEW_ENGINE: LazyLock<Regex> = LazyLock::new(|| {
        let pattern = r#"(?:(?-u:\b)setViewEngine\(|["']view engine["'],)\s*["']([\w-]+)["']"#;
        Regex::new(pattern).unwrap()
    });
    // Of `unplugin-icons`
    static ICONS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"["']~icons/([\w-]+)/"#).unwrap());
    // Tests compile components, and styles can come from other packages.
    static LANGUAGE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?-u:\b)lang=\\?["']([a-z]+)|\.(less|sass|scss|styl)["'?]"#).unwrap()
    });
    let languages = LANGUAGE.captures_iter(source);
    let compilers = languages
        .filter_map(|language| language.get(1).or(language.get(2)))
        .flat_map(|language| files::compilers_of(language.as_str()));
    let engines = VIEW_ENGINE.captures_iter(source);
    let mut found: Vec<String> = engines.map(|engine| engine[1].to_string()).collect();
    let icons = ICONS.captures_iter(source);
    found.extend(compilers.map(String::from));
    found.extend(icons.map(|icons| format!("@iconify-json/{}", &icons[1])));
    literals::visit(source, &mut |text| {
        found.extend(installed_names(text));
        // Tests write the code of small projects.
        if text.contains("import") || text.contains("require") {
            let imported = scan::scan_text(text);
            found.extend(imported.iter().filter_map(|name| package_name(name)));
        }
        if text.len() < 100 && !text.contains(char::is_whitespace) {
            let is_file = text
                .rsplit_once('/')
                .is_some_and(|(_, file)| file.contains('.'));
            let name = package_name(text);
            found.extend(name.filter(|name| is_file || name.contains(['-', '/', '.'])));
        }
    });
    found.retain(|name| deps.contains(name));
    found
}

/// The packages in paths such as `../node_modules/a/b.css`. A program in
/// `node_modules/.bin` stands for the package of that name.
fn installed_names(text: &str) -> impl Iterator<Item = String> + '_ {
    let paths = text.split("node_modules/").skip(1);
    paths.filter_map(|path| {
        let path = path.strip_prefix(".bin/").unwrap_or(path);
        let is_end = |char: char| char.is_whitespace() || "\"'`()<>$\\".contains(char);
        package_name(path.split(is_end).next()?)
    })
}

/// Finds what the file mentions.
pub fn find(path: &Path, kind: Kind, source: &str, index: &Index) -> Vec<String> {
    let tool = match kind {
        Kind::EslintConfig => "eslint".to_string(),
        _ => files::tool(path),
    };
    let mut names = Names::new(index, tool);
    match kind {
        Kind::Manifest => {
            let manifest = value::parse_json(source).unwrap_or_default();
            find_in_manifest(&manifest, &mut names);
        }
        Kind::Script | Kind::EslintConfig => {
            literals::visit(source, &mut |text| names.add_literal(text))
        }
        Kind::Data => {
            // Windows paths
            let source = source.replace("\\\\", "/");
            for line in lines(&source) {
                names.add_command(line);
            }
        }
        Kind::TsConfig => {
            let mut config = value::parse_json(source).unwrap_or_default();
            if let Some(Value::Object(options)) = config.get_mut("compilerOptions") {
                // These rename imports.
                options.remove("paths");
            }
            add_strings(&config, &mut names);
            names.add_package("typescript");
        }
        Kind::Style => {
            for name in literals::style_imports(source) {
                names.add_package(name);
            }
        }
        Kind::Markup => {
            let imported = scan::scan_text(source).into_iter();
            for name in imported.chain(installed_names(source)) {
                names.add_package(&name);
            }
        }
    }
    for name in files::compilers(path, source) {
        names.add_package(name);
    }
    if matches!(kind, Kind::Script | Kind::Data) {
        // Such as `"style": "scss"` in `angular.json`, or the path of a style.
        static LANGUAGE: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r#"["'.](less|sass|scss|styl|stylus)["']"#).unwrap());
        for language in LANGUAGE.captures_iter(source) {
            files::compilers_of(&language[1]).for_each(|name| names.add_package(name));
        }
    }
    names.found
}

fn find_in_manifest(manifest: &Value, names: &mut Names) {
    let scripts = manifest.get("scripts").and_then(Value::as_object);
    names.scripts = scripts
        .into_iter()
        .flatten()
        .map(|(name, _)| name.clone())
        .collect();
    // Husky 0 runs scripts by their names.
    let hooks = ["commitmsg", "precommit", "prepush"];
    if names
        .scripts
        .iter()
        .any(|name| hooks.contains(&name.as_str()))
    {
        names.add_package("husky");
    }
    for command in scripts.into_iter().flat_map(|scripts| scripts.values()) {
        names.add_command(command.as_str().unwrap_or_default());
    }
    for (property, value) in manifest.as_object().into_iter().flatten() {
        if !DESCRIPTIVE.contains(&property.as_str()) {
            // `simple-git-hooks: {...}` is for the package of that name.
            names.add_package(match property.as_str() {
                "gitHooks" => "yorkie",
                name => name,
            });
            names.set_tool(property.to_lowercase());
            add_strings(value, names);
        }
    }
}

/// Adds the keys too, because many tools map names to options.
fn add_strings(value: &Value, names: &mut Names) {
    match value {
        Value::String(text) => names.add_literal(text),
        Value::Array(items) => items.iter().for_each(|item| add_strings(item, names)),
        Value::Object(map) => {
            for (key, value) in map {
                if value != &Value::Bool(false) {
                    names.add_literal(key);
                    add_strings(value, names);
                }
            }
        }
        _ => {}
    }
}

/// The lines without their comments.
fn lines(source: &str) -> impl Iterator<Item = &str> {
    source.lines().filter_map(|line| {
        let line = line.trim();
        let is_comment = line.starts_with("//") || line.starts_with('#');
        let end = line
            .find(" #")
            .or_else(|| line.find(" // "))
            .unwrap_or(line.len());
        (!is_comment).then(|| &line[..end])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_names_in_code() {
        let deps = ["sinon", "qunit", "a-b", "tool", "@a/b", "word"].map(String::from);
        let source = "copy({ 'sinon/pkg/sinon.js': 'qunit/qunit' }, 'a-b', 'word', 'word games.');
            run(`node_modules/.bin/tool${ end }`); link('../node_modules/@a/b/style.css')";
        assert_eq!(
            find_in_code(source, &deps),
            ["sinon", "a-b", "tool", "@a/b"]
        );
        let source = "write(`\nimport a from 'word/a';\n${ b }\nrequire('tool')`)";
        assert_eq!(find_in_code(source, &deps), ["word", "tool"]);
    }
}
