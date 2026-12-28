use std::{env, fs, path::PathBuf, process};

fn create(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = env::temp_dir().join(format!("depclean-{}-{name}", process::id()));
    for (file, content) in files {
        let path = dir.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    dir
}

/// Runs without options, as in CI.
fn run(name: &str, files: &[(&str, &str)]) -> (String, u8) {
    run_with(name, files, &[]).unwrap()
}

fn run_with(
    name: &str,
    files: &[(&str, &str)],
    options: &[&str],
) -> Result<(String, u8), (String, u8)> {
    let dir = create(name, files);
    let mut args = vec![dir.to_string_lossy().into_owned()];
    args.extend(options.iter().map(ToString::to_string));
    let output = depclean::run(&args);
    fs::remove_dir_all(&dir).unwrap();
    output.map(|output| (output.report, output.code))
}

#[test]
fn reports_only_unused_dependencies() {
    let files = [
        (
            "package.json",
            "{\n  \"dependencies\": {\n    \"used\": \"1\",\n    \"unused\": \"1\"\n  }\n}",
        ),
        ("node_modules/used/package.json", r#"{ "name": "used" }"#),
        (
            "index.js",
            "import 'used'; import 'unlisted'; import './missing'",
        ),
        ("other.js", ""),
    ];
    let (output, code) = run("default", &files);
    let start = "Unused dependencies (1)\n  unused  package.json:4:6\n\nRemove them:\n  cd ";
    let end = " && npm uninstall unused\n\nOr keep one with this in package.json:\n  \
               \"depclean\": { \"ignoreDependencies\": [\"name\"] }";
    assert!(output.starts_with(start), "{output}");
    assert!(output.ends_with(end), "{output}");
    assert_eq!(code, 1);
}

#[test]
fn accepts_what_the_report_suggests() {
    let files = [(
        "package.json",
        r#"{ "dependencies": { "a": "1" }, "depclean": { "ignoreDependencies": ["a"] } }"#,
    )];
    assert_eq!(run("suggestion", &files), (String::new(), 0));
}

#[test]
fn says_what_makes_the_result_worse() {
    let files = [
        ("package.json", r#"{ "dependencies": { "a": "1" } }"#),
        ("knip.js", "module.exports = load()"),
    ];
    let (output, _) = run("notes", &files);
    assert!(output.contains("the packages aren't installed"), "{output}");
    assert!(output.contains("knip.js was left out"), "{output}");
}

#[test]
fn knows_indirect_uses() {
    let files = [
        (
            "package.json",
            r#"{
                "workspaces": ["packages/*"],
                "devDependencies": { "copied": "1", "linked": "1", "runner": "1", "yorkie": "1" },
                "gitHooks": { "pre-commit": "true" }
            }"#,
        ),
        (
            "build.js",
            "copy('copied/dist/a.js'); run(`node_modules/.bin/runner${end}`)",
        ),
        (
            "docs/index.html",
            "<link rel=\"stylesheet\" href=\"../node_modules/linked/index.css\">",
        ),
        (
            "packages/peer/package.json",
            r#"{ "peerDependencies": { "host": "1" }, "devDependencies": { "host": "1" } }"#,
        ),
        // Something builds this from the source of the other one.
        (
            "packages/generated/package.json",
            r#"{ "name": "generated", "main": "index.js", "dependencies": { "bundled": "1", "unused": "1" } }"#,
        ),
        (
            "packages/generated/index.js",
            "module.exports = require('./build.js')",
        ),
        (
            "packages/source/package.json",
            r#"{ "name": "source", "main": "index.js" }"#,
        ),
        ("packages/source/index.js", "import 'bundled'"),
    ];
    let (output, _) = run("indirect", &files);
    let found: Vec<&str> = output
        .lines()
        .filter(|line| line.contains("package.json:"))
        .collect();
    assert_eq!(
        found,
        [
            "  unused  packages/generated/package.json:1:79",
            "Or keep one with this in package.json:"
        ]
    );
}

#[test]
fn reads_configurations_of_other_workspaces() {
    let config = "import { config } from '@a/config/next'; export default config()";
    let shared = "export const config = () => ({
        turbopack: { rules: { '*.svg': { loaders: ['loader'] } } },
    })";
    let files = [
        ("package.json", r#"{ "workspaces": ["app", "config"] }"#),
        (
            "app/package.json",
            r#"{ "scripts": { "dev": "next dev" }, "dependencies": { "@a/config": "1", "loader": "1", "next": "1", "unused": "1" } }"#,
        ),
        ("app/next.config.js", config),
        (
            "config/package.json",
            r#"{ "name": "@a/config", "exports": { "./*": "./src/*.js" } }"#,
        ),
        ("config/src/next.js", shared),
    ];
    let (output, _) = run("shared", &files);
    let lines = output
        .lines()
        .filter(|line| line.contains("package.json:1"));
    let found: Vec<&str> = lines.collect();
    assert!(
        matches!(found[..], [line] if line.starts_with("  unused  app/")),
        "{output}"
    );
}

#[test]
fn mocks_use_packages() {
    let test = "jest.mock('mocked', () => ({})); jest.mock('made-up', f, { virtual: true })";
    let files = [
        (
            "package.json",
            r#"{ "devDependencies": { "jest": "1", "mocked": "1", "unused": "1" } }"#,
        ),
        ("a.test.js", test),
    ];
    let (output, _) = run("mocks", &files);
    assert!(output.contains("  unused  package.json"), "{output}");
    assert!(!output.contains("mocked"), "{output}");
}

#[test]
fn marks_lines_on_github() {
    let manifest = "{\n  \"dependencies\": {\n    \"unused\": \"1\"\n  }\n}";
    let dir = create("github", &[("app, 1/package.json", manifest)]);
    let root = fs::canonicalize(&dir).unwrap();
    let app = root.join("app, 1").to_string_lossy().into_owned();
    let output = depclean::run_in(
        &[app],
        depclean::Place {
            repository: root.to_str(),
            has_colors: false,
        },
    )
    .unwrap();
    fs::remove_dir_all(&dir).unwrap();
    let last = output.report.lines().last().unwrap();
    assert_eq!(
        last,
        "::error file=app%2C 1/package.json,line=3,col=6,title=Unused dependencies::unused"
    );
    assert_eq!(output.code, 1);
}

#[test]
fn says_what_is_wrong() {
    let run =
        |args: &[&str]| depclean::run(&args.iter().map(ToString::to_string).collect::<Vec<_>>());
    let error = |text: &str, code| Err((text.to_string(), code));
    assert_eq!(run(&["--oops"]), error("Unknown option: --oops", 2));
    assert_eq!(run(&["--include=file"]).unwrap_err().1, 2);
}

#[test]
fn finds_settings_without_use() {
    let manifest = r#"{ "depclean": { "ignoreDependencies": ["gone"], "entry": ["gone.js"] } }"#;
    let dir = create("hints", &[("package.json", manifest)]);
    let dir_name = dir.to_string_lossy().into_owned();
    let output = depclean::run(std::slice::from_ref(&dir_name)).unwrap();
    let quiet = depclean::run(&[dir_name, "--no-config-hints".to_string()]).unwrap();
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        output.notes,
        "Configuration hints (1)\n\
         gone  Remove from package.json → depclean → ignoreDependencies"
    );
    assert_eq!((output.code, quiet.notes), (0, String::new()));
}

#[test]
fn needs_no_installed_packages() {
    let manifest = r#"{
        "main": "a.js",
        "scripts": { "a": "run-s b c", "b": "attw --pack" },
        "dependencies": { "http-errors": "1", "unused": "1" },
        "devDependencies": { "npm-run-all2": "1", "@arethetypeswrong/cli": "1" }
    }"#;
    let files = [
        ("package.json", manifest),
        // The root can be in the list too.
        ("pnpm-workspace.yaml", "packages: ['.', 'b']"),
        ("a.js", "import 'http-errors';"),
        ("b/package.json", "{}"),
    ];
    let (output, _) = run("not-installed", &files);
    let lines = output
        .lines()
        .filter(|line| line.contains(" package.json:4"));
    let found: Vec<&str> = lines.collect();
    assert!(
        matches!(found[..], [line] if line.starts_with("  unused  ")),
        "{output}"
    );
}

#[test]
fn directories_can_have_names_of_packages() {
    let manifest = r#"{ "main": "a.js", "dependencies": { "directory-name": "1" } }"#;
    let files = [
        ("package.json", r#"{ "workspaces": ["*"] }"#),
        ("directory-name/package.json", manifest),
        ("directory-name/a.js", "import 'directory-name';"),
    ];
    assert_eq!(run("same-name", &files), (String::new(), 0));
}

/// Gives the names of the unused packages.
fn find_unused(name: &str, files: &[(&str, &str)]) -> Vec<String> {
    let (output, _) = run(name, files);
    let lines = output
        .lines()
        .filter(|line| line.contains("  package.json:") || line.contains("/package.json:"));
    let names = lines.filter_map(|line| line.split_whitespace().next());
    names.map(String::from).collect()
}

#[test]
fn knows_peers_from_lockfiles() {
    let manifest =
        r#"{ "dependencies": { "@a/b": "1", "peer": "1", "@types/peer": "1", "c": "1" } }"#;
    let locks = [
        (
            "package-lock.json",
            r#"{ "packages": { "node_modules/@a/b": { "peerDependencies": { "peer": "1" } } } }"#,
        ),
        (
            "bun.lock",
            r#"{ "packages": { "@a/b": ["@a/b@1.0.0", "", { "peerDependencies": { "peer": "1" }, }, "sha512"], } }"#,
        ),
        (
            "pnpm-lock.yaml",
            "packages:\n\n  '@a/b@1.0.0':\n    peerDependencies:\n      peer: 1\n",
        ),
        (
            "yarn.lock",
            "\"@a/b@npm:1\":\n  version: 1.0.0\n  peerDependencies:\n    peer: 1\n",
        ),
    ];
    for (file, lock) in locks {
        let files = [
            ("package.json", manifest),
            ("index.js", "import '@a/b'"),
            (file, lock),
        ];
        assert_eq!(find_unused("lockfiles", &files), ["c"], "{file}");
    }
}

#[test]
fn knows_commands_from_lockfiles() {
    let files = [
        (
            "package.json",
            r#"{ "scripts": { "a": "run-it" }, "devDependencies": { "@a/cli": "1", "b": "1" } }"#,
        ),
        (
            "package-lock.json",
            r#"{ "packages": { "node_modules/@a/cli": { "bin": { "run-it": "cli.js" } } } }"#,
        ),
    ];
    assert_eq!(find_unused("commands", &files), ["b"]);
}

#[test]
fn knows_tools_by_their_configuration() {
    let files = [
        (
            "package.json",
            r#"{
                "scripts": { "precommit": "true", "build": "webpack", "format": "nx format:write" },
                "devDependencies": {
                    "@babel/register": "1", "eslint": "1", "husky": "1", "prettier": "1", "webpack-cli": "1"
                }
            }"#,
        ),
        ("webpack.config.babel.js", "export default {}"),
    ];
    assert_eq!(find_unused("tools", &files), ["eslint"]);
}

#[test]
fn knows_native_modules() {
    let files = [
        (
            "package.json",
            r#"{ "dependencies": { "react-native-a": "1", "react-native-b": "1", "react-native-c": "1", "react-native-d": "1" } }"#,
        ),
        ("android/settings.gradle", "include ':react-native-a'"),
        (
            "ios/App.xcodeproj/project.pbxproj",
            "path = \"../node_modules/react-native-b/ios/B.xcodeproj\";",
        ),
        (
            "ios/Podfile",
            "pod 'C', :path => '../node_modules/react-native-c'",
        ),
    ];
    assert_eq!(find_unused("native", &files), ["react-native-d"]);
}

#[test]
fn knows_names_that_code_shortens() {
    let files = [
        (
            "package.json",
            r#"{
                "main": "index.js",
                "dependencies": {
                    "@iconify-json/a": "1", "@iconify-json/b": "1", "ejs": "1", "hbs": "1", "pug": "1"
                }
            }"#,
        ),
        (
            "index.js",
            "import '~icons/a/x'; app.setViewEngine('hbs'); app.set('view engine', 'ejs')",
        ),
    ];
    assert_eq!(find_unused("short", &files), ["@iconify-json/b", "pug"]);
}

#[test]
fn knows_shared_configuration_of_eslint() {
    let files = [
        ("package.json", r#"{ "workspaces": ["packages/*"] }"#),
        (
            "packages/eslint-config/package.json",
            r#"{
                "exports": { "./a": "./src/a.js" },
                "dependencies": { "eslint-plugin-jest": "1", "eslint-plugin-react": "1" }
            }"#,
        ),
        (
            "packages/eslint-config/src/a.js",
            "module.exports = { extends: ['plugin:jest/recommended'] }",
        ),
    ];
    assert_eq!(
        find_unused("eslint-config", &files),
        ["eslint-plugin-react"]
    );
}

#[test]
fn knows_implicit_dependencies_of_nx() {
    let files = [
        (
            "package.json",
            r#"{
                "workspaces": ["apps/*", "libs/*"],
                "scripts": { "build": "nx build web" },
                "devDependencies": { "nx": "1" }
            }"#,
        ),
        ("nx.json", "{}"),
        ("libs/styles/package.json", r#"{ "name": "@a/styles" }"#),
        ("libs/assets/package.json", r#"{ "name": "@a/assets" }"#),
        (
            "apps/web/package.json",
            r#"{ "name": "@a/web", "devDependencies": { "@a/assets": "*", "@a/styles": "*" } }"#,
        ),
        (
            "apps/web/project.json",
            r#"{ "implicitDependencies": ["styles"] }"#,
        ),
    ];
    assert_eq!(find_unused("nx", &files), ["@a/assets"]);
}

#[test]
fn knows_peers_of_workspaces() {
    let files = [
        ("package.json", r#"{ "workspaces": ["packages/*"] }"#),
        (
            "packages/a/package.json",
            r#"{ "name": "@a/a", "peerDependencies": { "peer": "1" } }"#,
        ),
        (
            "packages/b/package.json",
            r#"{ "main": "b.js", "dependencies": { "@a/a": "*", "peer": "1", "c": "1" } }"#,
        ),
        ("packages/b/b.js", "import '@a/a'"),
    ];
    assert_eq!(find_unused("workspaces", &files), ["c"]);
}

#[test]
fn keeps_settings_that_code_changes() {
    let files = [
        ("package.json", r#"{ "devDependencies": { "a": "1", "b": "1" } }"#),
        (
            "knip.config.js",
            "const config = { workspaces: { '.': { ignoreDependencies: ['a'] } } };
            if (!process.env.CI) {
                config.workspaces = Object.fromEntries(
                    Object.entries(config.workspaces).map(([name, value]) => [name, name ? value : {}]),
                );
            }
            export default config;",
        ),
    ];
    assert_eq!(find_unused("changed", &files), ["b"]);
}

#[test]
fn knows_languages_of_components_in_tests() {
    let files = [
        (
            "package.json",
            r#"{ "main": "a.js", "devDependencies": { "pug": "1", "other": "1" } }"#,
        ),
        ("a.js", r#"compile('<template lang="pug">h1 A</template>')"#),
    ];
    assert_eq!(find_unused("languages", &files), ["other"]);
}

#[test]
fn follows_aliases_without_the_extended_configuration() {
    let files = [
        ("package.json", "{}"),
        (
            "site/tsconfig.json",
            r#"{
                "extends": "missing/tsconfig",
                "compilerOptions": { "paths": { "@libs/*": ["./src/libs/*"] } }
            }"#,
        ),
        ("site/src/index.ts", "import '@libs/a'; import '@libs/b'"),
        ("site/src/libs/a.ts", ""),
    ];
    let dir = create("aliases", &files);
    let dir_name = dir.to_string_lossy().into_owned();
    let args = ["--include", "unlisted,unresolved"].map(String::from);
    let output = depclean::run(&[&[dir_name], &args[..]].concat()).unwrap();
    fs::remove_dir_all(&dir).unwrap();
    assert!(output.report.contains("1:26"), "{}", output.report);
    assert!(!output.report.contains("1:8"), "{}", output.report);
}

#[test]
fn knows_faster_builds_of_docusaurus() {
    let manifest = r#"{
        "scripts": { "build": "docusaurus build" },
        "dependencies": { "@docusaurus/core": "3" },
        "devDependencies": { "@docusaurus/faster": "3" }
    }"#;
    for (future, expected) in [
        ("{ v4: { fasterByDefault: true } }", 0),
        ("{ faster: true }", 0),
        ("{ v4: true }", 0),
        ("{ faster: false }", 1),
    ] {
        let config = format!("module.exports = {{ future: {future} }}");
        let files = [
            ("package.json", manifest),
            ("docusaurus.config.js", &config),
        ];
        assert_eq!(find_unused("faster", &files).len(), expected, "{future}");
    }
}

#[test]
fn files_can_need_a_compiler_that_nothing_names() {
    let manifest = r#"{ "devDependencies": { "@tsrx/solid": "1", "imported": "1" } }"#;
    let files = [
        ("package.json", manifest),
        ("src/Document.tsrx", "import 'imported';"),
    ];
    assert_eq!(run("tsrx", &files), (String::new(), 0));
}

#[test]
fn aliases_can_start_with_a_hash() {
    let files = [
        (
            "package.json",
            r#"{ "main": "a.js", "devDependencies": { "webpack": "1" }, "dependencies": { "b": "1" } }"#,
        ),
        (
            "tsconfig.json",
            r#"{ "compilerOptions": { "baseUrl": "." } }"#,
        ),
        (
            "webpack.config.js",
            "module.exports = { resolve: { alias: { '#*': './src/*' } } };",
        ),
        ("a.js", "import '#file';"),
        ("src/file.js", "import 'b';"),
    ];
    assert_eq!(run("hash", &files), (String::new(), 0));
}

#[test]
fn next_can_need_the_compiler_of_react() {
    let manifest = r#"{
        "scripts": { "dev": "next dev" },
        "dependencies": { "next": "1", "babel-plugin-react-compiler": "1" }
    }"#;
    let files = |config| [("package.json", manifest), ("next.config.js", config)];
    let (output, code) = run("compiler", &files("export default { reactCompiler: true }"));
    assert_eq!((output.as_str(), code), ("", 0));
    let (output, code) = run("no-compiler", &files("export default {}"));
    assert!(output.contains("babel-plugin-react-compiler"), "{output}");
    assert_eq!(code, 1);
}

#[test]
fn mistakes_in_the_configuration_are_errors() {
    let manifest = r#"{ "depclean": { "ignoreDependency": ["a"] }, "dependencies": { "a": "1" } }"#;
    let error = run_with("mistake", &[("package.json", manifest)], &[]).unwrap_err();
    assert_eq!(
        error,
        (
            "ERROR: Invalid input (unrecognized_keys: ignoreDependency)".to_string(),
            2
        )
    );
}

#[test]
fn configuration_can_be_yaml() {
    let files = [
        (
            "package.json",
            r#"{ "dependencies": { "a": "1", "b": "1" } }"#,
        ),
        ("knip.yaml", "ignoreDependencies: [a, b]"),
    ];
    let output = run_with("yaml", &files, &["--config", "knip.yaml"]);
    assert_eq!(output, Ok((String::new(), 0)));
}

#[test]
fn compilers_need_something_to_compile() {
    let manifest = r#"{
        "scripts": { "build": "vite build && ng build" },
        "dependencies": { "sass": "1", "ui": "1", "vite": "1", "@angular/cli": "1" }
    }"#;
    let code = |source| [("package.json", manifest), ("index.js", source)];
    assert_eq!(find_unused("sass-code", &code("import 'ui';")), ["sass"]);
    assert!(find_unused("sass-import", &code("import 'ui/index.scss';")).is_empty());
    let with = |file, source| {
        [
            ("package.json", manifest),
            ("index.js", "import 'ui';"),
            (file, source),
        ]
    };
    assert!(find_unused("sass-file", &with("src/a.scss", "a {}")).is_empty());
    let config = r#"{ "inlineStyleLanguage": "scss" }"#;
    assert!(find_unused("sass-config", &with("angular.json", config)).is_empty());
}

#[test]
fn configuration_can_import() {
    for source in ["./config/ignored", "#config/ignored"] {
        let config = format!(
            "import {{ ignored }} from '{source}'; export default {{ ignoreDependencies: ignored }};"
        );
        let paths = r##"{ "compilerOptions": { "paths": { "#config/*": ["./config/*"] } } }"##;
        let files = [
            (
                "package.json",
                r#"{ "dependencies": { "a": "1", "b": "1" } }"#,
            ),
            ("tsconfig.json", paths),
            ("knip.ts", &config),
            ("config/ignored.ts", "export const ignored = ['a'];"),
        ];
        assert_eq!(find_unused("config-imports", &files), ["b"], "{source}");
    }
}

#[test]
fn reads_shared_configuration_of_installed_packages() {
    let files = [
        (
            "package.json",
            r#"{
                "scripts": { "test": "vitest" },
                "devDependencies": { "vitest": "1", "@org/vitest-config": "1", "a": "1" }
            }"#,
        ),
        (
            "vitest.config.ts",
            "export { default } from '@org/vitest-config/strict';",
        ),
        ("spec/a.js", "import 'a';"),
        ("node_modules/vitest/package.json", r#"{ "bin": "a.js" }"#),
        (
            "node_modules/@org/vitest-config/package.json",
            r#"{ "exports": { "./strict": "./b.js" }, "dependencies": { "its-own": "1" } }"#,
        ),
        (
            "node_modules/@org/vitest-config/b.js",
            "export default { test: { include: ['spec/*.js'], reporters: ['its-own'] } };",
        ),
        ("node_modules/its-own/package.json", "{}"),
        ("other.js", ""),
    ];
    let output = run_with("installed-config", &files, &["--include", "files,unlisted"]);
    assert_eq!(output.unwrap().0, "Unused files (1)\n  other.js");
}

#[test]
fn says_how_to_remove_them() {
    let files = [
        (
            "package.json",
            r#"{ "workspaces": ["packages/*"], "devDependencies": { "a": "1", "b": "1" } }"#,
        ),
        ("pnpm-lock.yaml", ""),
        (
            "packages/c/package.json",
            r#"{ "name": "c", "dependencies": { "d": "1" } }"#,
        ),
    ];
    let (output, _) = run("remove", &files);
    assert!(output.contains(" && pnpm remove a b\n"), "{output}");
    let command = " && pnpm --filter ./packages/c remove d\n";
    assert!(output.contains(command), "{output}");
    // Something else can need what production doesn't.
    let (output, _) = run_with("remove-production", &files, &["--production"]).unwrap();
    assert!(output.contains("Remove them, or keep one"), "{output}");
}

#[test]
fn warns_about_unused_packages_that_run_code() {
    let files = [
        (
            "package.json",
            r#"{ "dependencies": { "a": "1", "b": "1", "c": "1", "used": "1" } }"#,
        ),
        (
            "node_modules/a/package.json",
            r#"{ "scripts": { "postinstall": "node a.js" } }"#,
        ),
        (
            "node_modules/b/package.json",
            r#"{ "scripts": { "test": "node a.js", "prepare": "node b.js" } }"#,
        ),
        ("node_modules/c/package.json", "{}"),
        ("node_modules/c/binding.gyp", "{}"),
        (
            "node_modules/used/package.json",
            r#"{ "scripts": { "install": "node a.js" } }"#,
        ),
        ("index.js", "import 'used'"),
    ];
    let (output, _) = run("install-scripts", &files);
    let warning =
        "Warning: nothing uses these, but they run code whenever they are installed:\n  a\n  c\n\n";
    assert!(output.contains(warning), "{output}");
}

/// `npm/depclean/package.json` starts a release, and `--version` has the other one.
#[test]
fn has_one_version() {
    let manifest = include_str!("../npm/depclean/package.json");
    let version = env!("CARGO_PKG_VERSION");
    assert!(manifest.contains(&format!("\"version\": \"{version}\"")));
    let changelog = include_str!("../CHANGELOG.md");
    let mut lines = changelog.lines();
    assert!(lines.any(|line| line == format!("## {version}")));
}

#[test]
fn colors_only_change_the_looks() {
    let manifest = r#"{ "dependencies": { "a": "1", "longer": "1" } }"#;
    let dir = create("colors", &[("package.json", manifest)]);
    let dir_name = dir.to_string_lossy().into_owned();
    let run = |args: &[&str], has_colors| {
        let args: Vec<String> = args.iter().map(ToString::to_string).collect();
        let place = depclean::Place {
            has_colors,
            ..depclean::Place::default()
        };
        depclean::run_in(&args, place).unwrap().report
    };
    let colored = run(&[&dir_name], true);
    let plain = run(&[&dir_name], false);
    let json = run(&[&dir_name, "--reporter", "json"], true);
    fs::remove_dir_all(&dir).unwrap();
    assert!(colored.contains("\u{1b}[31ma\u{1b}[0m       \u{1b}[2mpackage.json:1:22\u{1b}[0m"));
    let mut parts = colored.split("\u{1b}[");
    let first = parts.next().unwrap().to_string();
    let rest = parts.map(|part| part.split_once('m').unwrap().1);
    assert_eq!(first + &rest.collect::<String>(), plain);
    assert!(!json.contains('\u{1b}'));
}
