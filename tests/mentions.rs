//! Configuration files that depcheck, and so its tests, don't cover.

use std::{env, fs, process};

use serde_json::{json, Value};

/// Returns the unused development dependencies of a project with one file.
fn unused(file: &str, content: &str, deps: &[&str]) -> Vec<String> {
    let name = file.replace(|c: char| !c.is_ascii_alphanumeric(), "-");
    let dir = env::temp_dir().join(format!("depclean-{}-{name}", process::id()));
    fs::create_dir_all(&dir).unwrap();
    let deps: Value = deps
        .iter()
        .map(|dep| (dep.to_string(), json!("*")))
        .collect();
    let mut manifest = json!({});
    if file == "package.json" {
        manifest = serde_json::from_str(content).unwrap();
    } else {
        fs::write(dir.join(file), content).unwrap();
    }
    manifest["devDependencies"] = deps;
    fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
    let run = |option: &str| {
        let args = [&dir.to_string_lossy(), option].map(String::from);
        let output = depclean::run(&args).unwrap().report;
        serde_json::from_str::<Value>(&output).unwrap()
    };
    let depcheck = run("--json");
    let report = run("--reporter=details");
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(depcheck["missing"], json!({}), "{file}");
    let unused: Vec<String> = serde_json::from_value(depcheck["devDependencies"].clone()).unwrap();
    let issues = report["issues"]["devDependencies"]["package.json"].as_array();
    let issues = issues.into_iter().flatten();
    let symbols: Vec<_> = issues
        .map(|issue| issue["symbol"].as_str().unwrap())
        .collect();
    assert_eq!(symbols, unused, "{file}");
    unused
}

#[test]
fn finds_mentioned_packages() {
    let cases: &[(&str, &str, &[&str])] = &[
        (
            "vitest.config.ts",
            "import { x } from './x'; export default x({ test: { environment: 'happy-dom', coverage: { provider: 'v8' } } })",
            &["happy-dom", "@vitest/coverage-v8"],
        ),
        (
            "eslint.config.js",
            "export default x([{ settings: { 'import/resolver': { typescript: true } } }])",
            &["eslint-import-resolver-typescript"],
        ),
        (
            "postcss.config.js",
            "module.exports = { plugins: { autoprefixer: {}, '@tailwindcss/postcss': {} } }",
            &["autoprefixer", "@tailwindcss/postcss"],
        ),
        (".postcssrc.json", r#"{ "plugins": ["cssnano"] }"#, &["cssnano"]),
        (".prettierrc", "plugins:\n  - prettier-plugin-a", &["prettier-plugin-a"]),
        (
            "commitlint.config.mjs",
            "export default { extends: ['@commitlint/config-conventional', 'angular'] }",
            &["@commitlint/config-conventional", "@commitlint/config-angular"],
        ),
        (
            ".stylelintrc.json",
            r#"{ "extends": "stylelint-config-a", "plugins": ["stylelint-b/lib"] }"#,
            &["stylelint-config-a", "stylelint-b"],
        ),
        (
            ".releaserc",
            r#"{ "plugins": [["@semantic-release/git", { "a": "b" }]] }"#,
            &["@semantic-release/git"],
        ),
        (
            "package.json",
            r#"{ "prettier": { "plugins": ["prettier-plugin-a"] }, "release": { "plugins": ["b"] } }"#,
            &["prettier-plugin-a", "b"],
        ),
    ];
    for (file, content, deps) in cases {
        let mut deps = deps.to_vec();
        deps.push("not-used");
        assert_eq!(unused(file, content, &deps), ["not-used"], "{file}");
    }
}

#[test]
fn workspaces_use_packages_of_the_root() {
    let dir = env::temp_dir().join(format!("depclean-{}-workspaces", process::id()));
    let files = [
        (
            "package.json",
            r#"{ "workspaces": ["packages/*"], "dependencies": { "a": "*", "b": "*", "c": "*" } }"#,
        ),
        (
            "packages/x/package.json",
            r#"{ "dependencies": { "b": "*" } }"#,
        ),
        (
            "packages/x/index.js",
            "import 'a'; import 'b'; import 'not-declared'",
        ),
    ];
    for (file, content) in files {
        let path = dir.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    let args = [dir.to_string_lossy().into_owned(), "--json".to_string()];
    let result = depclean::run(&args);
    fs::remove_dir_all(&dir).unwrap();
    let report: Value = serde_json::from_str(&result.unwrap().report).unwrap();
    assert_eq!(report["dependencies"], json!(["b", "c"]));
    assert_eq!(report["missing"], json!({}));
}

#[test]
fn strings_in_code_count_but_types_do_not() {
    let code = "import type { a } from 'type-only';
export * from 're-exported';
load('by-name/plugin');
export const text = 'word';";
    let deps = ["by-name", "re-exported", "type-only", "un-used", "word"];
    assert_eq!(unused("index.ts", code, &deps), ["un-used", "word"]);
}
