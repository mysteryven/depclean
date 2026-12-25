use std::{env, fs, process};

use serde_json::Value;

#[test]
fn looks_at_production_code() {
    let dir = env::temp_dir().join(format!("depclean-{}-production", process::id()));
    let files = [
        (
            "package.json",
            r#"{
                "workspaces": ["packages/*"],
                "scripts": { "start": "node run.js", "build": "node build.js", "lint": "missing-cli" },
                "dependencies": { "shared": "1", "tool": "1" },
                "devDependencies": { "dev": "1" }
            }"#,
        ),
        (
            "knip.json",
            r#"{ "entry": ["index.js!", "test.js"], "workspaces": { ".": { "entry": ["index.js!", "test.js"] } } }"#,
        ),
        ("index.js", "import './used'"),
        (
            "used.js",
            "import 'shared'; /** @internal */ export const a = 1",
        ),
        ("run.js", ""),
        ("build.js", "import 'tool'"),
        ("test.js", "import 'dev'; import 'tool'; import './helper'"),
        ("helper.js", ""),
        ("packages/a/package.json", r#"{ "name": "a" }"#),
        ("packages/a/index.js", "import 'shared'"),
    ];
    for (file, content) in files {
        let path = dir.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    let find = |more: &[&str]| {
        let dir = dir.to_string_lossy();
        let args = [
            &["--directory", &*dir, "--reporter=details", "--include=all"],
            more,
        ]
        .concat();
        let args: Vec<_> = args.into_iter().map(String::from).collect();
        let report: Value = serde_json::from_str(&depclean::run(&args).unwrap().report).unwrap();
        let mut found = Vec::new();
        for (kind, files) in report["issues"].as_object().unwrap() {
            for (file, issues) in files.as_object().unwrap() {
                for issue in issues.as_array().unwrap() {
                    let symbol = issue["symbol"].as_str().unwrap();
                    found.push(match kind.as_str() {
                        "files" => format!("{kind} {file}"),
                        _ => format!("{kind} {file} {symbol}"),
                    });
                }
            }
        }
        found.sort();
        found
    };
    let [all, production, strict] = [&[][..], &["--production"], &["--strict"]].map(find);
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        all,
        ["binaries package.json missing-cli", "exports used.js a"]
    );
    // Only tests use `helper.js`, and only a script for development runs `build.js`.
    let unused = [
        "dependencies package.json tool",
        "files build.js",
        "files helper.js",
    ];
    assert_eq!(production, unused);
    let unlisted = "unlisted packages/a/index.js shared";
    assert_eq!(strict, [&unused[..], &[unlisted]].concat());
}
