use std::{env, fs, process};

use serde_json::Value;

#[test]
fn finds_unused_files() {
    let dir = env::temp_dir().join(format!("depclean-{}-files", process::id()));
    let files = [
        (
            "package.json",
            r#"{ "main": "dist/index.js", "workspaces": ["packages/*"] }"#,
        ),
        (
            "tsconfig.json",
            r#"{ "compilerOptions": { "rootDir": "src", "outDir": "dist" } }"#,
        ),
        ("knip.json", r#"{ "ignore": ["src/ignored.ts"] }"#),
        (".gitignore", "generated"),
        (
            "src/index.ts",
            "import { a } from './used.js'; import 'x/feature'",
        ),
        (
            "src/used.ts",
            "new URL('./worker.ts', import.meta.url);\nexport const a = 1, b = 2;",
        ),
        (
            "src/worker.ts",
            "import './missing'; import './generated/b'; import './used'",
        ),
        ("src/unused.ts", "import './unused-too'"),
        ("src/unused-too.ts", ""),
        ("src/ignored.ts", ""),
        ("src/generated/a.ts", ""),
        ("src/globals.d.ts", "declare const a: string"),
        (
            "packages/x/package.json",
            r#"{ "name": "x", "exports": { "./*": "./lib/*.js" } }"#,
        ),
        ("packages/x/lib/feature.js", ""),
        ("packages/x/other.js", ""),
    ];
    for (file, content) in files {
        let path = dir.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    let run = |more: &[&str]| {
        let dir = dir.to_string_lossy();
        let args = [&["--directory", &*dir, "--reporter=details"], more].concat();
        depclean::run(&args.into_iter().map(String::from).collect::<Vec<_>>())
    };
    let result = run(&["--include=all"]);
    let cycles = run(&["--cycles"]);
    fs::remove_dir_all(&dir).unwrap();
    let depclean::Output {
        report: output,
        code,
        ..
    } = result.unwrap();
    let report: Value = serde_json::from_str(&output).unwrap();
    let unused = ["packages/x/other.js", "src/unused-too.ts", "src/unused.ts"];
    let files = report["issues"]["files"].as_object().unwrap();
    assert_eq!(files.keys().collect::<Vec<_>>(), unused);
    assert_eq!(report["counters"]["processed"], 8);
    assert_eq!(report["counters"]["total"], 9);
    let export = &report["issues"]["exports"]["src/used.ts"][0];
    assert_eq!(export["symbol"], "b");
    assert_eq!((&export["line"], &export["col"]), (&2.into(), &21.into()));
    let missing = &report["issues"]["unresolved"]["src/worker.ts"];
    assert_eq!(missing.as_array().unwrap().len(), 1);
    assert_eq!(missing[0]["symbol"], "./missing");
    assert_eq!(code, 1);
    // `new URL()` doesn't import, so there is no cycle.
    let depclean::Output {
        report: output,
        code,
        ..
    } = cycles.unwrap();
    assert_eq!((output.contains("cycles"), code), (false, 0));
}
