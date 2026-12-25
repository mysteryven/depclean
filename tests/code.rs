use std::{env, fs, process};

use serde_json::Value;

#[test]
fn follows_commands_and_patterns_in_code() {
    let dir = env::temp_dir().join(format!("depclean-{}-code", process::id()));
    let files = [
        (
            "package.json",
            r#"{ "devDependencies": { "execa": "1", "vite": "1", "unused": "1" } }"#,
        ),
        (
            "src/index.js",
            r#"
            import { exec as run, spawn } from "node:child_process";
            import { register } from "node:module";
            import { glob } from "node:fs/promises";
            import { execaCommand } from "execa";
            import "vite";
            run(`node ./run.js ${flag} && not-installed`);
            spawn(process.execPath, ["--title", "my app", "./spawned.js"]);
            execaCommand("node ./execa.js");
            $`node ./shell.js ${flag}`;
            /run/.exec("not-a-command");
            import.meta.glob(["./pages/*.js", "!./pages/skipped.js"]);
            import.meta.glob("./text/*.js", { query: "?raw" });
            glob("*.js", { cwd: "tasks" });
            glob("*.js", { cwd: "others", exclude });
            register("./hook.js", import.meta.url);
            // Without webpack, this is something else.
            require.context("./context");
            "#,
        ),
        ("src/run.js", "export const run = 1;"),
        ("src/spawned.js", ""),
        ("src/execa.js", ""),
        ("src/shell.js", ""),
        ("src/hook.js", ""),
        ("src/pages/home.js", "export const page = 1;"),
        ("src/pages/skipped.js", ""),
        ("src/text/raw.js", "export const text = 1;"),
        ("src/context/a.js", ""),
        ("tasks/task.js", ""),
        ("others/other.js", ""),
    ];
    for (file, content) in files {
        let path = dir.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    let dir_text = dir.to_string_lossy();
    let args = [
        "--directory",
        &*dir_text,
        "--reporter=details",
        "--include=all",
        "--include-entry-exports",
    ];
    let result = depclean::run(&args.map(String::from));
    fs::remove_dir_all(&dir).unwrap();
    let report: Value = serde_json::from_str(&result.unwrap().report).unwrap();
    let symbols = |kind: &str| -> Vec<&str> {
        let files = report["issues"][kind].as_object().into_iter().flatten();
        let issues = files.flat_map(|(_, issues)| issues.as_array().unwrap());
        issues
            .map(|issue| issue["symbol"].as_str().unwrap())
            .collect()
    };
    assert_eq!(
        symbols("files"),
        [
            "others/other.js",
            "src/context/a.js",
            "src/pages/skipped.js"
        ]
    );
    assert_eq!(symbols("binaries"), ["not-installed"]);
    assert_eq!(symbols("devDependencies"), ["unused"]);
    // Only the text of that file is used, and the others belong to tools.
    assert_eq!(symbols("exports"), ["text"]);
}
