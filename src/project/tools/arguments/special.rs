//! Programs whose arguments mean more than a configuration file.

use std::path::Path;

use serde_json::Value;

use crate::{
    package::read_json,
    project::{
        args::Args,
        commands::Context,
        inputs::Input,
        path::join,
        tools::{
            self, file, is_internal, major, markdown, module_or_package, table, testing, vite,
            web::VITEPRESS_FILES,
        },
    },
};

use super::{with_config, Program, CONFIGURED, NODE, NODE_STRINGS, PROGRAM};

pub fn is_dir(context: &Context, path: &str) -> bool {
    Path::new(&join(&context.dir, path)).is_dir()
}

/// The last `--config`, unless the tool looks for it in `--root`.
fn config_without_root(tool: &'static str, args: &Args, context: &Context) -> Vec<Input> {
    let path = args.get("config").filter(|_| !args.is_given("root"));
    let path = path.map(|path| Input::config(tool, path).at(Some(context.dir.clone())));
    path.into_iter().collect()
}

fn tsconfig(path: &str) -> String {
    match path.ends_with(".json") {
        true => path.to_string(),
        false => join(path, "tsconfig.json"),
    }
}

/// The full name of a preset or plugin of Babel.
fn babel_name(name: &str, kind: &str) -> String {
    if name.starts_with(['.', '/']) {
        return name.to_string();
    }
    if let Some(name) = name.strip_prefix("module:") {
        return name.to_string();
    }
    let parts: Vec<&str> = name.split('/').collect();
    let prefix = format!("babel-{kind}");
    match parts[..] {
        [scope] if scope.starts_with('@') => format!("{scope}/{prefix}"),
        ["@babel", rest] if !rest.starts_with(kind) => format!("@babel/{kind}-{rest}"),
        ["@babel", _] => name.to_string(),
        [scope, rest] if scope.starts_with('@') && !rest.contains(&prefix) => {
            format!("{scope}/{prefix}-{rest}")
        }
        [rest] if !rest.starts_with(&prefix) => format!("{prefix}-{rest}"),
        _ => name.to_string(),
    }
}

fn babel_packages(args: &Args) -> Vec<Input> {
    let mut inputs = Vec::new();
    for (option, kind) in [("presets", "preset"), ("plugins", "plugin")] {
        let names = args.all(option).flat_map(|names| names.split(','));
        let names = names.map(str::trim).filter(|name| !name.is_empty());
        inputs.extend(names.map(|name| Input::module(babel_name(name, kind))));
    }
    if (inputs.iter()).any(|input| input.name == "@babel/plugin-transform-runtime") {
        inputs.push(Input::package("@babel/runtime").optional(true));
    }
    inputs
}

fn rollup_plugins(args: &Args, context: &Context) -> Vec<Input> {
    let values = args.all("plugin").chain(args.all("configPlugin"));
    let names = values.flat_map(|value| match value.contains(['=', '{', '}']) {
        true => vec![value],
        false => value.split(',').collect(),
    });
    let names = names.filter(|name| !name.is_empty() && !name.starts_with('{'));
    let names = names.map(|name| {
        let name = name.split('=').next().unwrap_or(name);
        if name.starts_with('.')
            || name.starts_with("rollup-plugin-")
            || name.contains(['/', '@', '\\'])
        {
            return Input::module(name);
        }
        let candidates = [
            format!("@rollup/plugin-{name}"),
            format!("rollup-plugin-{name}"),
            name.to_string(),
        ];
        let listed = candidates
            .iter()
            .find(|name| tools::lists(context.manifest, name));
        Input::module(listed.unwrap_or(&candidates[0]))
    });
    names.collect()
}

fn eslint_formatter(name: &str, context: &Context) -> Input {
    let name = name.replace('\\', "/");
    if !name.starts_with('@') && name.contains('/') {
        return Input::module(match is_internal(&name) {
            true => name,
            false => format!("./{name}"),
        });
    }
    let is_old = major(context.manifest, "eslint").is_some_and(|version| version < 9);
    let is_built_in = match name.as_str() {
        "html" | "json-with-metadata" | "json" | "stylish" => true,
        "checkstyle" | "compact" | "jslint-xml" | "junit" | "tap" | "unix" | "visualstudio" => {
            is_old
        }
        _ => false,
    };
    const PREFIX: &str = "eslint-formatter";
    let full_name = match name.split_once('/') {
        Some((_, id)) if id == PREFIX || id.starts_with("eslint-formatter-") => name,
        Some((scope, id)) => format!("{scope}/{PREFIX}-{id}"),
        None if name.starts_with('@') => format!("{name}/{PREFIX}"),
        None if name.starts_with("eslint-formatter-") => name,
        None => format!("{PREFIX}-{name}"),
    };
    Input::package(full_name).optional(is_built_in)
}

fn vitest(args: &Args, context: &Context) -> Vec<Input> {
    let root = join(&context.dir, args.get("root").unwrap_or("."));
    let mut inputs = Vec::new();
    if args.has("ui") {
        inputs.push(Input::package("@vitest/ui").optional(true));
    }
    match args.get("coverage.provider") {
        Some(provider) => {
            let custom = args.get("coverage.customProviderModule");
            inputs.extend(vite::coverage_provider(provider, custom, &root));
        }
        None if args.has("coverage") || args.has_nested("coverage") => {
            inputs.push(Input::package("@vitest/coverage-v8").optional(true));
        }
        None => {}
    }
    let reporters = args.all("reporter");
    inputs.extend(reporters.filter_map(|name| vite::reporter(name, &root)));
    let environment = args.get("environment");
    inputs.extend(environment.and_then(|name| vite::environment(name, Some(&root))));
    let checker = args.get("typecheck.checker");
    inputs.extend(checker.map(|name| vite::checker(name, &root)));
    inputs
}

fn mocha(args: &Args, context: &Context) -> Vec<Input> {
    let suffix = testing::mocha_files(args.all("extension"));
    let rest = args.rest.iter().filter(|arg| !arg.starts_with('-'));
    let files = args.positionals.iter().chain(rest).map(String::as_str);
    let files = files.chain(args.all("spec")).chain(args.all("file"));
    let files = files.map(|path| {
        Input::entry(match is_dir(context, path) {
            true => {
                let path = path.strip_suffix('/').unwrap_or(path);
                let below = if args.has("recursive") { "**/" } else { "" };
                format!("{path}/{below}{suffix}")
            }
            false => path.to_string(),
        })
    });
    let ignored = args
        .all("ignore")
        .map(|path| Input::entry(format!("!{path}")));
    let reporter = args.get("reporter").and_then(testing::mocha_reporter);
    files.chain(ignored).chain(reporter).collect()
}

fn postcss_uses(args: Vec<String>) -> Vec<String> {
    // Each value after `--use` is a plugin, up to the next option.
    let mut is_list = false;
    let args = args.into_iter().flat_map(|arg| {
        if !arg.starts_with('-') {
            return match is_list && !arg.ends_with(".css") {
                true => vec!["--use".to_string(), arg],
                false => vec![arg],
            };
        }
        is_list = matches!(arg.as_str(), "-u" | "--use");
        if is_list {
            Vec::new()
        } else {
            vec![arg]
        }
    });
    args.collect()
}

const TSDOWN: Program = Program {
    tool: "tsdown",
    booleans: &[
        "attw",
        "clean",
        "deps.skip-node-modules-bundle",
        "deps.skipNodeModulesBundle",
        "devtools",
        "dts",
        "exe",
        "exports",
        "fail-on-warn",
        "failOnWarn",
        "minify",
        "publint",
        "report",
        "shims",
        "silent",
        "sourcemap",
        "treeshake",
        "unbundle",
        "unused",
        "write",
    ],
    adjust: |args| {
        if matches!(args.first().map(String::as_str), Some("create" | "migrate")) {
            return Vec::new();
        }
        let mut previous = "";
        let kept = args.iter().filter(|arg| {
            let before = std::mem::replace(&mut previous, arg.as_str());
            let is_mode = before == "--sourcemap" && matches!(arg.as_str(), "inline" | "hidden");
            !is_mode && (before != "--watch" || arg.starts_with('-'))
        });
        kept.cloned().collect()
    },
    others: |args, _| {
        let entries = args.positionals.iter().map(String::as_str);
        let entries = entries.chain(args.all("entry")).chain(args.nested("entry"));
        let mut inputs: Vec<Input> = entries
            .map(|path| Input::entry(path).production())
            .collect();
        for option in ["deps.neverBundle", "deps.never-bundle", "external"] {
            inputs.extend(
                args.all(option)
                    .map(|name| Input::package(name).optional(true)),
            );
        }
        for (option, name) in [("publint", "publint"), ("attw", "@arethetypeswrong/core")] {
            if args.has(option) {
                inputs.push(Input::package(name).optional(true));
            }
        }
        inputs
    },
    ..CONFIGURED
};

const PLAYWRIGHT: Program = Program {
    tool: "playwright",
    strings: &[&["config"]],
    aliases: &[("config", &["c"])],
    adjust: |args| {
        let args = args.into_iter();
        args.filter(|arg| !matches!(arg.as_str(), "install" | "test"))
            .collect()
    },
    files: super::first_file,
    others: |args, context| {
        let configs = args.all("config").map(|path| {
            let is_script = [".js", ".mjs", ".cjs", ".ts", ".mts", ".cts"]
                .iter()
                .any(|extension| path.ends_with(extension));
            let path = match is_script {
                true => path.to_string(),
                false => format!("./{}", join(path, "playwright.config")),
            };
            Input::config("playwright", path).at(context.known_dir())
        });
        const REPORTERS: &[&str] = &[
            "dot", "line", "list", "junit", "html", "blob", "json", "github", "null", "failures",
            "perfetto", "coverage",
        ];
        let reporters = args.all("reporter").chain(args.all("add-reporter"));
        let reporters = reporters.flat_map(|names| names.split(','));
        let reporters = reporters.filter(|name| !REPORTERS.contains(name));
        let reporters = reporters.map(|name| Input::module(name).at(Some(context.dir.clone())));
        configs.chain(reporters).collect()
    },
    ..PROGRAM
};

const BABEL_NODE: Program = Program {
    tool: "babel-node",
    stops_early: false,
    strings: &[
        NODE_STRINGS,
        &[
            "config-file",
            "env-name",
            "extensions",
            "ignore",
            "only",
            "plugins",
            "presets",
            "root-mode",
        ],
    ],
    aliases: &[
        ("conditions", &["C"]),
        ("eval", &["e"]),
        ("print", &["p"]),
        ("extensions", &["x"]),
        ("ignore", &["i"]),
        ("only", &["o"]),
        ("plugins", &["w"]),
        ("presets", &["b"]),
    ],
    files: |args| match ["eval", "print", "run"]
        .iter()
        .any(|name| args.is_given(name))
    {
        true => &[],
        false => super::first_file(args),
    },
    others: |args, context| {
        let path = args.get("config-file");
        let path = path.map(|path| Input::config("babel", path).at(Some(context.dir.clone())));
        path.into_iter().chain(babel_packages(args)).collect()
    },
    ..NODE
};

const MOCHA: Program = Program {
    tool: "mocha",
    has_imports: true,
    booleans: &[
        "allow-uncaught",
        "async-only",
        "bail",
        "check-leaks",
        "colors",
        "delay",
        "diff",
        "dry-run",
        "exit",
        "forbid-only",
        "forbid-pending",
        "inline-diffs",
        "invert",
        "parallel",
        "recursive",
        "sort",
        "watch",
    ],
    aliases: &[
        ("async-only", &["A"]),
        ("bail", &["b"]),
        ("colors", &["c"]),
        ("fgrep", &["f"]),
        ("grep", &["g"]),
        ("invert", &["i"]),
        ("jobs", &["j"]),
        ("node-option", &["n"]),
        ("parallel", &["p"]),
        ("reporter", &["R"]),
        ("reporter-option", &["O"]),
        ("slow", &["s"]),
        ("sort", &["S"]),
        ("timeout", &["t"]),
        ("ui", &["u"]),
        ("watch", &["w"]),
    ],
    strings: &[&["extension", "file", "ignore", "reporter", "spec"]],
    others: mocha,
    ..with_config(&["config"])
};

const TYPESCRIPT: Program = Program {
    tool: "typescript",
    strings: &[&["project"]],
    booleans: &["build", "clean", "dry", "force", "stopBuildOnErrors"],
    aliases: &[
        ("project", &["p"]),
        ("build", &["b"]),
        ("verbose", &["v"]),
        ("dry", &["d"]),
        ("force", &["f"]),
        ("watch", &["w"]),
    ],
    others: |args, context| tsconfigs("typescript", args, context),
    ..PROGRAM
};

/// The files that `--project` and `--build` name.
fn tsconfigs(tool: &'static str, args: &Args, context: &Context) -> Vec<Input> {
    let projects = args.all("project").map(tsconfig);
    let projects = projects.map(|path| Input::config(tool, path).at(context.known_dir()));
    let built = args.positionals.iter().filter(|_| args.has("build"));
    let built = built.map(|path| Input::config(tool, tsconfig(path)).at(Some(context.dir.clone())));
    projects.chain(built).collect()
}

/// A tool that only has `--config` when there is no `--root`.
const fn in_root(others: fn(&Args, &Context) -> Vec<Input>) -> Program {
    Program {
        strings: &[&["config", "root"]],
        others,
        ..PROGRAM
    }
}

pub fn find(binary: &str) -> Option<Program> {
    Some(match binary {
        "tsc" | "tsgo" => TYPESCRIPT,
        "tsrs" => Program {
            tool: "tsrs",
            others: |args, context| tsconfigs("tsrs", args, context),
            ..TYPESCRIPT
        },
        "tsdown" => TSDOWN,
        "playwright" => PLAYWRIGHT,
        "babel-node" => BABEL_NODE,
        "mocha" => MOCHA,
        "babel" => Program {
            tool: "babel",
            strings: &[&["presets", "plugins"]],
            others: |args, _| babel_packages(args),
            ..with_config(&["config-file"])
        },
        "vitest" => Program {
            tool: "vitest",
            aliases: &[("config", &["c"]), ("root", &["r"])],
            others: vitest,
            ..CONFIGURED
        },
        "vite" => Program {
            tool: "vite",
            strings: &[&["mode"]],
            aliases: &[("config", &["c"]), ("mode", &["m"])],
            others: |args, context| {
                let path = args
                    .get("ssr")
                    .filter(|_| super::is_command(args, &["build"]));
                let path = path.map(|path| file(path).at(Some(context.dir.clone())).production());
                path.into_iter().collect()
            },
            ..CONFIGURED
        },
        "oxlint" => Program {
            tool: "oxlint",
            booleans: &["type-aware"],
            others: |args, _| match args.has("type-aware") {
                true => vec![Input::package("tsrs").optional(true)],
                false => Vec::new(),
            },
            ..CONFIGURED
        },
        "eslint" => Program {
            tool: "eslint",
            aliases: &[("config", &["c"]), ("format", &["f"])],
            others: |args, context| {
                let inspector = args.has("inspect-config");
                let inspector =
                    inspector.then(|| Input::package("@eslint/config-inspector").optional(true));
                let formatters = args.all("format");
                let formatters = formatters.map(|name| eslint_formatter(name, context));
                inspector.into_iter().chain(formatters).collect()
            },
            ..CONFIGURED
        },
        // React Email
        "email" => Program {
            tool: "react-email",
            aliases: &[("dir", &["d"])],
            others: |args, context| {
                let has_preview = super::is_command(args, &["build", "dev", "start"]);
                let is_old = major(context.manifest, "react-email").is_some_and(|major| major < 6);
                let preview = has_preview.then(|| match is_old {
                    true => Input::package("@react-email/preview-server"),
                    false => Input::package("@react-email/ui"),
                });
                let dir = args
                    .get("dir")
                    .map(|dir| Input::entry(join(dir, "**/*.tsx")));
                preview.into_iter().chain(dir).collect()
            },
            ..PROGRAM
        },
        "vitepress" => Program {
            tool: "vitepress",
            others: |args, _| match &args.positionals[..] {
                [_, root, ..] if super::is_command(args, &["dev", "build", "preview", "serve"]) => {
                    let files = VITEPRESS_FILES.iter();
                    files.map(|path| Input::entry(join(root, path))).collect()
                }
                _ => Vec::new(),
            },
            ..PROGRAM
        },
        "stylelint" => Program {
            tool: "stylelint",
            aliases: &[
                ("config", &["c"]),
                ("custom-formatter", &["customFormatter"]),
                ("custom-syntax", &["customSyntax"]),
            ],
            modules: &["custom-formatter", "custom-syntax"],
            ..CONFIGURED
        },
        "prettier" => Program {
            tool: "prettier",
            modules: &["plugin"],
            ..with_config(&["config"])
        },
        "prisma" => Program {
            tool: "prisma",
            others: |args, context| {
                let schema = args.get("schema").map(|path| match is_dir(context, path) {
                    true => Input::entry(join(&join(&context.dir, path), "**/*.prisma")),
                    false => file(path).at(Some(context.dir.clone())),
                });
                schema.into_iter().collect()
            },
            ..CONFIGURED
        },
        "webpack" | "webpack-dev-server" => Program {
            tool: "webpack",
            others: |args, _| {
                let mut inputs = vec![Input::package("webpack-cli")];
                if super::is_command(args, &["serve"]) {
                    inputs.push(Input::package("webpack-dev-server"));
                }
                inputs
            },
            ..CONFIGURED
        },
        "rollup" => Program {
            tool: "rollup",
            strings: &[&["plugin", "configPlugin", "watch.onEnd"]],
            aliases: &[("config", &["c"]), ("plugin", &["p"])],
            starts: |args, _| {
                super::Started::Script(args.all("watch.onEnd").collect::<Vec<_>>().join(" "))
            },
            others: rollup_plugins,
            ..CONFIGURED
        },
        "remark" => Program {
            tool: "remark",
            strings: &[&["use"]],
            aliases: &[("use", &["u"])],
            others: |args, context| {
                let names = args
                    .all("use")
                    .map(|name| name.split('=').next().unwrap_or(name));
                names
                    .map(|name| module_or_package(&markdown::remark_plugin(name, context.manifest)))
                    .collect()
            },
            ..PROGRAM
        },
        "textlint" => Program {
            tool: "textlint",
            strings: &[&["rule", "preset", "plugin"]],
            others: |args, context| {
                let list = |option| {
                    let names = args.all(option).flat_map(|names| names.split(','));
                    names.map(str::trim).filter(|name| !name.is_empty())
                };
                let presets = list("preset").map(|name| match name.contains("preset-") {
                    false if !is_internal(name) => format!("preset-{name}"),
                    _ => name.to_string(),
                });
                let rules = list("rule").map(String::from).chain(presets);
                let rules = rules.map(|name| ("textlint-rule-", name));
                let plugins = list("plugin").map(|name| ("textlint-plugin-", name.to_string()));
                let names = rules.chain(plugins);
                names
                    .map(|(prefix, name)| markdown::textlint_name(prefix, &name, context.manifest))
                    .map(|input| input.at(Some(context.dir.clone())))
                    .collect()
            },
            ..CONFIGURED
        },
        "postcss" => Program {
            tool: "postcss",
            aliases: &[("use", &["u"])],
            modules: &["use", "parser", "syntax", "stringifier"],
            adjust: postcss_uses,
            ..PROGRAM
        },
        "commitlint" => Program {
            tool: "commitlint",
            aliases: &[
                ("config", &["g"]),
                ("extends", &["x"]),
                ("parser-preset", &["p"]),
            ],
            modules: &["format", "parser-preset"],
            others: |args, _| {
                let names = args.all("extends").filter(|name| !name.starts_with('$'));
                let names = names.map(|name| match name {
                    _ if is_internal(name) => Input::config("commitlint", name),
                    _ if name.starts_with("commitlint-config-") => Input::package(name),
                    _ if name.starts_with('@') && name.contains('/') => Input::package(name),
                    _ if name.starts_with('@') => {
                        Input::package(format!("{name}/commitlint-config"))
                    }
                    _ => Input::package(format!("commitlint-config-{name}")),
                });
                names.collect()
            },
            ..with_config(&["config"])
        },
        "relay-compiler" => Program {
            tool: "relay",
            others: |args, _| {
                let path = args.positionals.first();
                path.map(|path| Input::config("relay", path))
                    .into_iter()
                    .collect()
            },
            ..CONFIGURED
        },
        "remotion" => Program {
            tool: "remotion",
            others: |args, _| {
                let words: Vec<&str> = args.positionals.iter().map(String::as_str).collect();
                let entry = |path: &str| file(path).optional(true).production();
                match words.as_slice() {
                    ["lambda", "sites", "create", path, ..] => {
                        vec![Input::package("@remotion/lambda"), entry(path)]
                    }
                    ["lambda", ..] => vec![Input::package("@remotion/lambda")],
                    ["cloudrun", ..] => vec![Input::package("@remotion/cloudrun")],
                    [_, path, ..] => vec![entry(path)],
                    _ => Vec::new(),
                }
            },
            ..with_config(&["config"])
        },
        "nest" => Program {
            tool: "nest",
            strings: &[&["config"]],
            aliases: &[("config", &["c"])],
            others: |args, context| {
                if !super::is_command(args, &["start", "build"]) {
                    return Vec::new();
                }
                let path = args.get("config").map(|path| Input::config("nest", path));
                let main = args.get("entryFile").into_iter().flat_map(|path| {
                    let config = args.get("config").unwrap_or("nest-cli.json");
                    let config = read_json(Path::new(&join(&context.dir, config)));
                    let config = config.unwrap_or_default();
                    let source = config.get("sourceRoot").and_then(Value::as_str);
                    let source = join(&context.dir, source.unwrap_or("src"));
                    [file(join(&source, path)), file(join(&context.dir, path))]
                });
                path.into_iter().chain(main).collect()
            },
            ..PROGRAM
        },
        "markdownlint" | "markdownlint-cli" | "markdownlint-cli2" => Program {
            tool: "markdownlint",
            aliases: &[("config", &["c"]), ("rules", &["r"])],
            modules: &["rules"],
            ..CONFIGURED
        },
        "graphql-codegen" => Program {
            tool: "graphql-codegen",
            aliases: &[("config", &["c"]), ("require", &["r"])],
            modules: &["require"],
            ..CONFIGURED
        },
        "tsup" => Program {
            tool: "tsup",
            booleans: &["clean"],
            others: |args, context| {
                if args.has_nested("entry") {
                    let files = args.nested("entry").into_iter().map(file);
                    let files = files.map(|input| input.at(Some(context.dir.clone())).production());
                    return files.collect();
                }
                args.positionals
                    .iter()
                    .map(|path| Input::entry(path).production())
                    .collect()
            },
            ..CONFIGURED
        },
        "esbuild" => Program {
            tool: "esbuild",
            is_boolean_default: true,
            others: |args, _| {
                args.positionals
                    .iter()
                    .map(|path| Input::entry(path).production())
                    .collect()
            },
            ..PROGRAM
        },
        "parcel" => Program {
            tool: "parcel",
            others: |args, _| {
                let is_named = super::is_command(args, &["build", "serve", "watch"]);
                let files = args.positionals[usize::from(is_named)..].iter();
                files.map(|path| Input::entry(path).production()).collect()
            },
            ..PROGRAM
        },
        "docusaurus" => Program {
            tool: "docusaurus",
            strings: &[&["config"]],
            others: |args, context| {
                let index = match args.positionals.first().map(String::as_str) {
                    Some("build" | "deploy" | "serve" | "start" | "write-translations") => 1,
                    Some("swizzle") => 3,
                    _ => return Vec::new(),
                };
                let dir = args.positionals.get(index).map_or(".", String::as_str);
                let path = args.get("config").unwrap_or("docusaurus.config");
                vec![Input::config("docusaurus", path).at(Some(join(&context.dir, dir)))]
            },
            ..PROGRAM
        },
        "cucumber-js" => Program {
            tool: "cucumber",
            modules: &["require-module", "loader"],
            strings: &[&["import", "require"]],
            aliases: &[
                ("config", &["c"]),
                ("import", &["i"]),
                ("loader", &["l"]),
                ("require", &["r"]),
            ],
            others: |args, context| {
                let find = |option: &str, extension: &str| -> Vec<Input> {
                    let paths = args.all(option).map(|path| match is_dir(context, path) {
                        true => Input::entry(format!("{path}/**/*{extension}")),
                        false => Input::entry(path),
                    });
                    paths.collect()
                };
                [find("import", ".@(js|cjs|mjs)"), find("require", ".js")].concat()
            },
            ..CONFIGURED
        },
        "typedoc" => Program {
            tool: "typedoc",
            strings: &[&["theme"]],
            modules: &["plugin"],
            others: |args, _| {
                args.all("theme")
                    .filter(|name| *name != "default")
                    .map(Input::module)
                    .collect()
            },
            ..with_config(&["options"])
        },
        "wdio" => Program {
            tool: "webdriver-io",
            booleans: &["cpuProf", "headless", "heapProf"],
            aliases: &[("cpuProf", &["cpu-prof"]), ("heapProf", &["heap-prof"])],
            others: |args, _| {
                let path = args
                    .positionals
                    .get(usize::from(super::is_command(args, &["run"])));
                let commands = ["config", "install", "repl", "session"];
                let path = path.filter(|path| !commands.contains(&path.as_str()));
                path.map(|path| Input::config("webdriver-io", path))
                    .into_iter()
                    .collect()
            },
            ..PROGRAM
        },
        "borp" => Program {
            tool: "borp",
            booleans: &[
                "coverage",
                "watch",
                "only",
                "no-timeout",
                "expose-gc",
                "check-coverage",
                "coverage-html",
            ],
            aliases: &[
                ("coverage", &["C"]),
                ("watch", &["w"]),
                ("only", &["o"]),
                ("reporter", &["r"]),
                ("pattern", &["p"]),
                ("ignore", &["i"]),
                ("timeout", &["t"]),
                ("concurrency", &["c"]),
                ("coverage-exclude", &["X"]),
            ],
            others: |args, _| {
                let files = args.positionals.iter().map(String::as_str);
                let files = files.chain(args.all("pattern")).map(Input::entry);
                let reporters = args.all("reporter").filter_map(testing::borp_reporter);
                files.chain(reporters).collect()
            },
            ..PROGRAM
        },
        "jasmine" => Program {
            tool: "jasmine",
            booleans: &["color", "fail-fast", "list-not-applicable", "no-color"],
            config: &["config"],
            modules: &["require", "reporter"],
            others: |args, _| {
                let commands = ["init", "examples", "help", "version"];
                let files = args.positionals.iter().map(String::as_str);
                // The rest are for environment variables.
                let files = files.filter(|arg| !commands.contains(arg) && !arg.contains('='));
                files.map(Input::entry).collect()
            },
            ..PROGRAM
        },
        "rstest" => Program {
            tool: "rstest",
            others: |args, _| {
                let environment = args.get("testEnvironment").filter(|name| *name != "node");
                environment.map(Input::package).into_iter().collect()
            },
            ..CONFIGURED
        },
        "web-test-runner" | "wtr" => Program {
            tool: "web-test-runner",
            strings: &[&["files"]],
            booleans: &[
                "coverage",
                "debug",
                "help",
                "manual",
                "node-resolve",
                "open",
                "playwright",
                "preserve-symlinks",
                "puppeteer",
                "static-logging",
                "update-snapshots",
                "watch",
            ],
            config: &["config"],
            others: |args, context| {
                let files = args.positionals.iter().chain(&args.rest);
                let files = files.map(String::as_str).chain(args.all("files"));
                let files = files.map(|path| testing::in_dir(&context.dir, path));
                let launcher = ["puppeteer", "playwright"].into_iter();
                let launcher = launcher.filter(|name| args.has(name));
                let launcher =
                    launcher.map(|name| Input::package(format!("@web/test-runner-{name}")));
                files.chain(launcher).collect()
            },
            ..PROGRAM
        },
        "karma" => Program {
            tool: "karma",
            others: |args, _| match &args.positionals[..] {
                [command, path, ..] if command == "start" => vec![Input::config("karma", path)],
                _ => Vec::new(),
            },
            ..PROGRAM
        },
        "stryker" => Program {
            tool: "stryker",
            booleans: &[
                "allowEmpty",
                "disableBail",
                "dryRunOnly",
                "force",
                "ignoreStatic",
                "incremental",
                "inPlace",
            ],
            others: |args, _| match &args.positionals[..] {
                [command, path, ..] if command == "run" => vec![Input::config("stryker", path)],
                _ => Vec::new(),
            },
            ..PROGRAM
        },
        "mastra" => Program {
            tool: "mastra",
            strings: &[&["dir", "tools"]],
            aliases: &[("dir", &["d"]), ("tools", &["t"])],
            others: |args, context| {
                if !super::is_command(args, &["dev", "build"]) {
                    return Vec::new();
                }
                let usual = table::find("mastra").production.iter();
                let usual = usual.filter(|pattern| !pattern.starts_with('!'));
                let mut patterns = Vec::new();
                if let Some(dir) = args.get("dir") {
                    patterns.extend(usual.map(|path| path.replacen("src/mastra", dir, 1)));
                }
                let tools = args.get("tools").unwrap_or_default().split(',');
                let tools = tools.map(str::trim).filter(|path| !path.is_empty());
                patterns.extend(tools.map(|path| match is_dir(context, path) {
                    true => join(path, "index.{js,ts}"),
                    false => path.to_string(),
                }));
                let patterns = patterns.into_iter();
                patterns
                    .map(|path| Input::entry(path).production())
                    .collect()
            },
            ..PROGRAM
        },
        "next" => Program {
            tool: "next",
            booleans: &["turbo", "turbopack"],
            others: |args, _| match &args.positionals[..] {
                [command, dir, ..] if matches!(command.as_str(), "dev" | "build" | "start") => {
                    vec![Input::config("next", join(dir, "next.config"))]
                }
                [command, ..] if command == "lint" => {
                    vec![Input::package("eslint").optional(true)]
                }
                _ => Vec::new(),
            },
            ..PROGRAM
        },
        "storybook" => Program {
            tool: "storybook",
            strings: &[&["config-dir"]],
            aliases: &[("config-dir", &["c"])],
            others: |args, context| {
                let dir = args.get("config-dir").map(|dir| join(&context.dir, dir));
                let path = dir.map(|dir| Input::config("storybook", join(&dir, "main")));
                path.into_iter().collect()
            },
            ..PROGRAM
        },
        "astro" => Program {
            tool: "astro",
            ..in_root(|args, context| config_without_root("astro", args, context))
        },
        "rslib" => Program {
            tool: "rslib",
            aliases: &[("config", &["c"]), ("root", &["r"])],
            ..in_root(|args, context| config_without_root("rslib", args, context))
        },
        "rsbuild" => Program {
            tool: "rsbuild",
            aliases: &[("config", &["c"]), ("root", &["r"])],
            ..in_root(|args, context| config_without_root("rsbuild", args, context))
        },
        "knex" => Program {
            tool: "knex",
            strings: &[&["cwd", "knexfile"]],
            others: |args, context| {
                let dir = args.get("cwd").map(|dir| join(&context.dir, dir));
                let dir = dir.unwrap_or_else(|| context.dir.clone());
                let path = args.get("knexfile");
                path.map(|path| Input::config("knex", path).at(Some(dir)))
                    .into_iter()
                    .collect()
            },
            ..PROGRAM
        },
        "danger" => Program {
            tool: "danger",
            aliases: &[("dangerfile", &["d"])],
            others: |args, _| args.get("dangerfile").map(file).into_iter().collect(),
            ..PROGRAM
        },
        "turbo" => Program {
            tool: "turbo",
            strings: &[&["config"]],
            others: |args, context| {
                let is_generator = super::is_command(args, &["gen", "generate"]);
                let path = args.get("config").filter(|_| is_generator);
                let path = path.map(|path| file(path).at(Some(context.dir.clone())));
                path.into_iter().collect()
            },
            ..PROGRAM
        },
        "svgr" => Program {
            tool: "svgr",
            strings: &[&["template", "index-template"]],
            others: |args, context| {
                let paths = args.all("template").chain(args.all("index-template"));
                paths
                    .map(|path| file(path).at(Some(context.dir.clone())))
                    .collect()
            },
            ..PROGRAM
        },
        "tailwindcss" => Program {
            tool: "tailwind",
            strings: &[&["input"]],
            aliases: &[("config", &["c"]), ("input", &["i"])],
            others: |args, context| {
                let path = args.get("input");
                let path = path.map(|path| file(path).at(Some(context.dir.clone())).production());
                path.into_iter().collect()
            },
            ..CONFIGURED
        },
        "tsd" => Program {
            tool: "tsd",
            strings: &[&["files"]],
            aliases: &[("files", &["f"]), ("typings", &["t"])],
            others: |args, _| {
                let dir = args.positionals.first();
                let tests = dir.map(|dir| Input::entry(format!("{dir}/**/*.test-d.{{ts,tsx}}")));
                args.all("files").map(Input::entry).chain(tests).collect()
            },
            ..PROGRAM
        },
        "semantic-release" => Program {
            tool: "semantic-release",
            aliases: &[("extends", &["e"])],
            others: |args, context| {
                let names = args.all("extends").flat_map(|names| names.split(','));
                let names = names
                    .map(str::trim)
                    .filter(|name| !matches!(*name, "" | "false"));
                let names = names.map(|name| match is_internal(name) {
                    true => Input::config("semantic-release", name).at(Some(context.dir.clone())),
                    false => Input::package(name),
                });
                names.collect()
            },
            ..PROGRAM
        },
        "railway" => Program {
            tool: "railway",
            modules: &["runner"],
            ..with_config(&["file"])
        },
        "electron-builder" => Program {
            tool: "electron-builder",
            adjust: |args| {
                let is_value = |arg: &String| {
                    let starts = ["-c.", "--c.", "-config.", "--config."];
                    starts.iter().any(|start| arg.starts_with(start))
                };
                args.into_iter().filter(|arg| !is_value(arg)).collect()
            },
            ..CONFIGURED
        },
        _ => return None,
    })
}
