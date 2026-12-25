use std::{env, fs, process};

use serde_json::Value;

#[test]
fn reads_scripts() {
    let dir = env::temp_dir().join(format!("depclean-{}-scripts", process::id()));
    let files = [
        (
            "package.json",
            r#"{
                "scripts": {
                    "build": "cd tools && node build.js",
                    "check": "cross-env CI=1 provider-cli && not-installed && echo done",
                    "test": "c8 node --import hook --test"
                },
                "devDependencies": { "c8": "1", "cross-env": "1", "hook": "1", "provider": "1", "unused": "1" }
            }"#,
        ),
        (
            "knip.json",
            r#"{ "ignoreDependencies": ["c8", "cross-env"], "ignoreBinaries": ["c8", "cross-env"] }"#,
        ),
        ("index.js", ""),
        ("tools/build.js", ""),
        ("tools/other.js", ""),
        ("lib/a.test.js", ""),
        (
            "node_modules/provider/package.json",
            r#"{ "name": "provider", "bin": { "provider-cli": "cli.js" } }"#,
        ),
    ];
    for (file, content) in files {
        let path = dir.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    let args = [
        &*dir.to_string_lossy(),
        "--reporter=details",
        "--include=all",
    ]
    .map(String::from);
    let result = depclean::run(&args);
    fs::remove_dir_all(&dir).unwrap();
    let report: Value = serde_json::from_str(&result.unwrap().report).unwrap();
    let symbols = |kind: &str| -> Vec<&str> {
        let files = report["issues"][kind].as_object().into_iter().flatten();
        let issues = files.flat_map(|(_, issues)| issues.as_array().unwrap());
        issues
            .map(|issue| issue["symbol"].as_str().unwrap())
            .collect()
    };
    assert_eq!(symbols("files"), ["tools/other.js"]);
    assert_eq!(symbols("devDependencies"), ["unused"]);
    assert_eq!(symbols("binaries"), ["not-installed"]);
    assert!(symbols("unlisted").is_empty());
}
