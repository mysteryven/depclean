use std::{env, fs, process};

use serde_json::{json, Value};

#[test]
fn suppresses_known_issues() {
    let dir = env::temp_dir().join(format!("depclean-{}-suppressions", process::id()));
    let write = |file: &str, content: &str| fs::write(dir.join(file), content).unwrap();
    let read = |file: &str| -> Value {
        serde_json::from_str(&fs::read_to_string(dir.join(file)).unwrap()).unwrap()
    };
    let run = |more: &[&str]| {
        let dir = dir.to_string_lossy();
        let args = [&["--directory", &*dir], more].concat();
        depclean::knip::run(&args.into_iter().map(String::from).collect::<Vec<_>>())
    };
    const FILE: &str = ".knip-suppressions.json";

    fs::create_dir_all(&dir).unwrap();
    write("package.json", r#"{ "dependencies": { "unused": "1" } }"#);
    write("index.js", "import './used'");
    write("used.js", "export const a = 1, b = 2");
    let (text, code, _) = run(&["--suppress-all"]).unwrap();
    assert_eq!(text, "Suppressions written to .knip-suppressions.json");
    assert_eq!(code, 0);
    assert_eq!(
        read(FILE)["suppressions"],
        json!({
            "package.json": { "dependencies": { "unused": {} } },
            "used.js": { "exports": { "a": {}, "b": {} } },
        })
    );
    let clean = ("(3 suppressed)".to_string(), 0, String::new());
    assert_eq!(run(&["--check-suppressions"]).unwrap(), clean);
    assert_eq!(run(&["--no-suppressions"]).unwrap().1, 1);

    // A new issue is reported, and the fixed one is out of date.
    write("used.js", "export const b = 2, c = 3");
    let before = fs::read(dir.join(FILE)).unwrap();
    let (text, code, warning) = run(&[]).unwrap();
    assert!(text.contains("c  used.js") && text.ends_with("(2 suppressed)"));
    assert!(warning.contains("1 suppression no longer applies"));
    assert_eq!(code, 1);
    assert_eq!(run(&["--files"]).unwrap().1, 0);
    assert_eq!(
        run(&["--exclude=exports", "--check-suppressions"])
            .unwrap()
            .1,
        0
    );
    assert_eq!(fs::read(dir.join(FILE)).unwrap(), before);

    let (text, ..) = run(&["--prune-suppressions"]).unwrap();
    assert_eq!(text, "Pruned 1 suppression from .knip-suppressions.json");
    let used = json!({ "exports": { "b": {} } });
    assert_eq!(read(FILE)["suppressions"]["used.js"], used);

    // What the user adds stays, and each mode has its own file.
    let note = r#"{ "version": 1, "suppressions": { "used.js": { "exports": { "b": { "why": "x" } } } } }"#;
    write(FILE, note);
    run(&["--production", "--suppress-all"]).unwrap();
    assert_eq!(fs::read_to_string(dir.join(FILE)).unwrap(), note);
    run(&["--suppress-all"]).unwrap();
    let used = json!({ "exports": { "b": { "why": "x" }, "c": {} } });
    assert_eq!(read(FILE)["suppressions"]["used.js"], used);

    for content in ["{", "[]", r#"{ "version": 2 }"#] {
        write(FILE, content);
        for flag in ["--suppress-all", "--prune-suppressions", "--no-exit-code"] {
            let error = run(&[flag]).unwrap_err();
            assert!(error.contains("suppressions file .knip-suppressions.json"));
            assert_eq!(fs::read_to_string(dir.join(FILE)).unwrap(), content);
        }
    }
    fs::remove_dir_all(&dir).unwrap();
}
