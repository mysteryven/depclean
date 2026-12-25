use std::{env, fs, process};

use serde_json::Value;

#[test]
fn reads_files_that_are_not_javascript() {
    let dir = env::temp_dir().join(format!("depclean-{}-compilers", process::id()));
    let files = [
        (
            "package.json",
            r#"{
                "workspaces": ["packages/*"],
                "dependencies": { "a-b": "*", "@b/c": "*", "unused": "*" },
                "devDependencies": { "sass": "*", "less": "*" }
            }"#,
        ),
        (
            "index.ts",
            "import './App.vue'; import './main.scss'; import './used'",
        ),
        (
            "App.vue",
            // This isn't followed, but the packages it names are in use.
            "<script>import 'a-b'; import './only-here'</script>",
        ),
        ("used.ts", ""),
        ("only-here.ts", ""),
        ("_vars.scss", ""),
        (
            "main.scss",
            "@use '@b/c/d'; @use './vars'; a { b: url('./e.png') } /* @use './unused' */",
        ),
        ("unused.scss", ""),
        ("Unused.vue", ""),
        // This workspace has no compiler for its own styles.
        ("packages/x/package.json", r#"{ "name": "x" }"#),
        ("packages/x/index.ts", "import './x.less'"),
        ("packages/x/x.less", "@import './y';"),
        ("packages/x/y.less", ""),
        ("packages/x/z.less", ""),
    ];
    for (file, content) in files {
        let path = dir.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    let args = [
        "--directory",
        &dir.to_string_lossy(),
        "--reporter=details",
        "--include=all",
    ];
    let result = depclean::run(&args.map(String::from));
    fs::remove_dir_all(&dir).unwrap();

    let report: Value = serde_json::from_str(&result.unwrap().report).unwrap();
    let issues = report["issues"].as_object().unwrap();
    assert_eq!(issues.keys().collect::<Vec<_>>(), ["dependencies", "files"]);
    let unused = issues["files"].as_object().unwrap();
    assert_eq!(
        unused.keys().collect::<Vec<_>>(),
        ["only-here.ts", "unused.scss"]
    );
    let unused = issues["dependencies"]["package.json"].as_array().unwrap();
    let unused: Vec<&Value> = unused.iter().map(|issue| &issue["symbol"]).collect();
    assert_eq!(unused, ["unused"]);
}
