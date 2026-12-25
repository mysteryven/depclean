use std::{env, fs, process};

use serde_json::{json, Value};

#[test]
fn finds_settings_and_tags_that_make_no_difference() {
    let dir = env::temp_dir().join(format!("depclean-{}-hints", process::id()));
    let files = [
        (
            "package.json",
            r#"{
                "main": "missing.js",
                "workspaces": ["packages/*"],
                "devDependencies": { "unused": "1" }
            }"#,
        ),
        (
            "knip.json",
            r#"{
                "entry": ["index.js", "other.js"],
                "ignore": ["old/**", "used.js", "dist/**", "none/**"],
                "ignoreDependencies": ["unused", "^nothing"],
                "tags": ["-keep"],
                "workspaces": {
                    ".": { "entry": ["index.js", "gone.js"] },
                    "packages/*": { "entry": ["index.js", "extra.js"], "ignoreBinaries": ["one", "none"] },
                    "apps/*": {}
                }
            }"#,
        ),
        (".gitignore", "dist"),
        ("index.js", "import { used } from './used'; used"),
        (
            "used.js",
            "/** @keep */ export const used = 1; /** @keep */ export const unused = 2",
        ),
        ("old/file.js", ""),
        (
            "packages/a/package.json",
            r#"{ "name": "a", "scripts": { "build": "one" } }"#,
        ),
        ("packages/a/index.js", ""),
        ("packages/b/package.json", r#"{ "name": "b" }"#),
        ("packages/b/index.js", ""),
        ("packages/b/extra.js", ""),
    ];
    for (file, content) in files {
        let path = dir.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    let args = [
        "--directory",
        dir.to_str().unwrap(),
        "--reporter=details",
        "--include=all",
    ];
    let depclean::Output {
        report: output,
        code,
        ..
    } = depclean::run(&args.map(String::from)).unwrap();
    fs::remove_dir_all(&dir).unwrap();

    assert_eq!(code, 0, "{output}");
    let report: Value = serde_json::from_str(&output).unwrap();
    // Only one of the packages needs `extra.js` and `one`, which is enough.
    let ignored = |name: &str, reason: &str| json!({ "type": "ignore", "identifier": name, "workspaceName": null, "reason": reason });
    let expected = json!([
        { "type": "package-entry", "identifier": "missing.js", "workspaceName": ".", "filePath": "package.json" },
        { "type": "entry-empty", "identifier": "gone.js", "workspaceName": ".", "configKey": "." },
        { "type": "ignoreDependencies", "identifier": { "$regex": "^nothing" }, "workspaceName": "." },
        { "type": "ignoreBinaries", "identifier": "none", "workspaceName": "packages/a", "configKey": "packages/*" },
        { "type": "workspaces", "identifier": "apps/*" },
        ignored("used.js", "no-issues"),
        ignored("dist/**", "gitignored"),
        ignored("none/**", "no-matches"),
        { "type": "entry-top-level", "identifier": "[index.js, …]" },
    ]);
    assert_eq!(report["configurationHints"], expected);
    let tag =
        json!([{ "type": "tag", "filePath": "used.js", "identifier": "used", "tagName": "@keep" }]);
    assert_eq!(report["tagHints"], tag);
}
