use std::{collections::BTreeSet, env, fs, process};

use serde_json::Value;

/// Returns the issues and how many files are in use.
fn find(name: &str, files: &[(&str, &str)], more: &[&str]) -> (BTreeSet<String>, u64) {
    let dir = env::temp_dir().join(format!("depclean-{}-{name}", process::id()));
    for (file, content) in files {
        let path = dir.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    let directory = dir.to_string_lossy();
    let args = [
        &[
            "--directory",
            &*directory,
            "--reporter=details",
            "--include=all",
        ],
        more,
    ]
    .concat();
    let args: Vec<_> = args.into_iter().map(String::from).collect();
    let report: Value = serde_json::from_str(&depclean::run(&args).unwrap().report).unwrap();
    fs::remove_dir_all(&dir).unwrap();
    let mut found = BTreeSet::new();
    for (kind, files) in report["issues"].as_object().unwrap() {
        for (file, issues) in files.as_object().unwrap() {
            for issue in issues.as_array().unwrap() {
                found.insert(format!(
                    "{kind} {file} {}",
                    issue["symbol"].as_str().unwrap()
                ));
            }
        }
    }
    (found, report["counters"]["processed"].as_u64().unwrap())
}

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(ToString::to_string).collect()
}

#[test]
fn finds_packages_in_tsconfig() {
    let files = [
        (
            "package.json",
            r#"{ "devDependencies": { "typescript": "1", "@tsconfig/node20": "1", "@types/chrome": "1", "ts-plugin": "1", "unused": "1" } }"#,
        ),
        (
            "tsconfig.json",
            r#"{
                "extends": "@tsconfig/node20/tsconfig.json",
                "compilerOptions": { "types": ["chrome", "missing"], "plugins": [{ "name": "ts-plugin" }] }
            }"#,
        ),
        ("index.ts", ""),
    ];
    let (found, _) = find("tsconfig", &files, &[]);
    assert_eq!(
        found,
        set(&[
            "devDependencies package.json unused",
            "unresolved tsconfig.json missing",
        ])
    );
}

#[test]
fn finds_packages_of_published_types() {
    let files = [
        (
            "package.json",
            r#"{
                "name": "a",
                "exports": { ".": { "types": "./dist/index.d.ts" }, "./*": { "types": "./dist/*.d.ts" }, "./hidden": null },
                "dependencies": { "used": "1", "nested": "1", "unused": "1" },
                "devDependencies": { "dev": "1" }
            }"#,
        ),
        (".gitignore", "dist"),
        ("index.ts", ""),
        (
            "dist/index.d.ts",
            "export { A } from './nested.js'; import type { B } from 'used'; export type C = import('dev').C",
        ),
        ("dist/nested.d.ts", "export { A } from 'nested'"),
        ("dist/hidden.d.ts", "export { A } from 'missing'"),
    ];
    let (found, _) = find("published", &files, &["--strict"]);
    assert_eq!(
        found,
        set(&[
            "dependencies package.json unused",
            "unlisted dist/index.d.ts dev",
        ])
    );
    let (found, _) = find("published-default", &files, &[]);
    assert_eq!(found, set(&["dependencies package.json unused"]));
}

#[test]
fn finds_files_that_patterns_name() {
    let files = [
        ("package.json", "{}"),
        ("knip.json", r#"{ "entry": ["index.js", "output/*.js"] }"#),
        (".gitignore", "output\nother"),
        ("output/a.js", "import 'missing'"),
        ("other/b.js", ""),
        (
            "index.js",
            "import { glob } from 'node:fs/promises'; glob('*.js', { cwd: './migrations' })",
        ),
        ("migrations/one.js", ""),
        ("unused.js", ""),
    ];
    let (found, processed) = find("patterns", &files, &[]);
    assert_eq!(
        found,
        set(&["files unused.js unused.js", "unlisted output/a.js missing"])
    );
    assert_eq!(processed, 4);
}
