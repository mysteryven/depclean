//! What the arguments of some tools mean.

use crate::project::{
    args::{self, Args, Options},
    shell::Word,
};

use super::{extract_binary, raw, Context, Input, Kind};

mod special;

/// A command that a tool starts.
enum Started {
    Nothing,
    /// Some of the arguments.
    Args(Vec<String>),
    Script(String),
}

#[derive(Clone, Copy)]
pub struct Tool {
    /// What the configuration calls it.
    plugin: &'static str,
    strings: &'static [&'static [&'static str]],
    booleans: &'static [&'static str],
    is_boolean_default: bool,
    stops_early: bool,
    aliases: &'static [(&'static str, &'static [&'static str])],
    /// Options with the path of a configuration file.
    config: &'static [&'static str],
    /// Options with the name of a package or file.
    modules: &'static [&'static str],
    /// Has `--import` and the like.
    has_imports: bool,
    adjust: fn(Vec<String>) -> Vec<String>,
    /// The files to run.
    files: fn(&Args) -> &[String],
    starts: fn(&Args, &[String]) -> Started,
    others: fn(&Args, &Context) -> Vec<Input>,
}

const TOOL: Tool = Tool {
    plugin: "",
    strings: &[],
    booleans: &[],
    is_boolean_default: false,
    stops_early: false,
    aliases: &[],
    config: &[],
    modules: &[],
    has_imports: false,
    adjust: |args| args,
    files: |_| &[],
    starts: |_, _| Started::Nothing,
    others: |_, _| Vec::new(),
};

/// Has `--config`, and `-c`.
const CONFIGURED: Tool = Tool {
    aliases: &[("config", &["c"])],
    config: &["config"],
    ..TOOL
};

const NODE_STRINGS: &[&str] = &[
    "allow-fs-read",
    "allow-fs-write",
    "build-snapshot-config",
    "conditions",
    "cpu-prof-dir",
    "cpu-prof-interval",
    "cpu-prof-name",
    "debug-port",
    "diagnostic-dir",
    "disable-proto",
    "disable-warning",
    "dns-result-order",
    "env-file",
    "env-file-if-exists",
    "eval",
    "experimental-config-file",
    "experimental-default-config-file",
    "experimental-package-map",
    "experimental-sea-config",
    "experimental-test-isolation",
    "experimental-test-tag-filter",
    "heap-prof-dir",
    "heap-prof-interval",
    "heap-prof-name",
    "heapsnapshot-near-heap-limit",
    "heapsnapshot-signal",
    "icu-data-dir",
    "input-type",
    "inspect-port",
    "inspect-publish-uid",
    "localstorage-file",
    "max-http-header-size",
    "max-old-space-size-percentage",
    "network-family-autoselection-attempt-timeout",
    "openssl-config",
    "print",
    "redirect-warnings",
    "report-dir",
    "report-directory",
    "report-filename",
    "report-signal",
    "run",
    "secure-heap",
    "secure-heap-min",
    "security-revert",
    "security-reverts",
    "snapshot-blob",
    "stack-trace-limit",
    "test-concurrency",
    "test-coverage-branches",
    "test-coverage-exclude",
    "test-coverage-functions",
    "test-coverage-include",
    "test-coverage-lines",
    "test-global-setup",
    "test-isolation",
    "test-name-pattern",
    "test-random-seed",
    "test-reporter",
    "test-reporter-destination",
    "test-rerun-failures",
    "test-shard",
    "test-skip-pattern",
    "test-timeout",
    "title",
    "tls-cipher-list",
    "tls-keylog",
    "trace-event-categories",
    "trace-event-file-pattern",
    "trace-require-module",
    "unhandled-rejections",
    "use-largepages",
    "v8-pool-size",
    "watch-kill-signal",
    "watch-path",
];

const NODE: Tool = Tool {
    plugin: "node",
    strings: &[NODE_STRINGS],
    is_boolean_default: true,
    stops_early: true,
    aliases: &[("conditions", &["C"]), ("eval", &["e"]), ("print", &["p"])],
    has_imports: true,
    files: |args| {
        if ["eval", "print", "run"]
            .iter()
            .any(|name| args.is_given(name))
        {
            return &[];
        }
        let files = &args.positionals[..];
        match files {
            _ if args.has("test") => files,
            [command, files @ ..] if command == "inspect" => &files[..files.len().min(1)],
            _ => &files[..files.len().min(1)],
        }
    },
    others: |args, _| {
        let is_built_in = |name: &&str| matches!(*name, "spec" | "tap" | "dot" | "junit" | "lcov");
        let reporters = args.all("test-reporter").filter(|name| !is_built_in(name));
        reporters
            .map(|name| Input::new(Kind::Module, name))
            .collect()
    },
    ..TOOL
};

fn first_file(args: &Args) -> &[String] {
    match args.positionals.is_empty() {
        true => &args.rest[..args.rest.len().min(1)],
        false => &args.positionals[..1],
    }
}

/// The command from the given positional on.
fn command_from(args: &Args, all: &[String], index: usize) -> Started {
    Started::Args(match args.positions.get(index) {
        Some(start) => all[*start..].to_vec(),
        None => args.rest.clone(),
    })
}

fn is_command(args: &Args, commands: &[&str]) -> bool {
    let command = args.positionals.first();
    command.is_some_and(|command| commands.contains(&command.as_str()))
}

fn without_watch(mut args: Vec<String>) -> Vec<String> {
    if args.first().is_some_and(|arg| arg == "watch") {
        args.remove(0);
    }
    args
}

pub fn is_glob(value: &str) -> bool {
    value.starts_with('!') || value.contains(['*', '+', '\\', '(', '|', '{', '^', '$'])
}

fn is_variable(arg: &str) -> bool {
    let name = arg.split_once('=').map_or("", |(name, _)| name);
    !name.is_empty()
        && name
            .chars()
            .all(|char| char.is_ascii_alphanumeric() || char == '_')
}

/// Quotes the value, since that can have spaces.
fn quote_variable(arg: &str) -> String {
    match arg.split_once('=') {
        Some((name, value)) => format!("{name}='{}'", value.replace('\'', r"'\''")),
        None => arg.to_string(),
    }
}

/// The command of `cross-env`, which starts with variables.
pub fn with_variables(words: &[Word], is_shell: bool) -> Vec<Word> {
    let count = words
        .iter()
        .take_while(|word| is_variable(&word.value))
        .count();
    let words = words.iter().enumerate();
    let words = words.map(|(index, word)| match index < count {
        true => raw(&quote_variable(&word.value)),
        false if is_shell => raw(&word.value),
        false => word.clone(),
    });
    words.collect()
}

const BUN_TESTS: &str = "**/*{.,_}{test,spec}.{js,jsx,ts,tsx,mjs,cjs,mts,cts}";

/// Bun takes `./`, `../` and `/` for paths. Others are part of a path.
fn bun_test_pattern(arg: &str) -> String {
    let is_path = ["/", "./", "../"]
        .iter()
        .any(|start| arg.starts_with(start));
    let name = arg.rsplit('/').next().unwrap_or(arg);
    let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
    let has_extension = !extension.is_empty() && extension.chars().all(char::is_alphanumeric);
    match arg {
        _ if arg.contains(['*', '{', '?']) || is_path && has_extension => arg.to_string(),
        _ if is_path => format!("{}/{BUN_TESTS}", arg.trim_end_matches('/')),
        "." => BUN_TESTS.to_string(),
        _ if BUN_TESTS.contains(extension) && extension.contains('s') && has_extension => {
            format!("**/*{arg}")
        }
        _ => BUN_TESTS.replace("**/*", &format!("**/*{arg}*{{/**/*,}}")),
    }
}

/// `bun test`.
pub const BUN_TEST: Tool = Tool {
    plugin: "bun",
    booleans: &["coverage"],
    strings: &[&["timeout", "rerun-each", "preload"]],
    aliases: &[("preload", &["r", "require", "import"])],
    others: |args, _| {
        let mut patterns: Vec<String> = args
            .positionals
            .iter()
            .map(|arg| bun_test_pattern(arg))
            .collect();
        if patterns.is_empty() {
            patterns.push(BUN_TESTS.to_string());
        }
        let patterns = patterns
            .into_iter()
            .map(|pattern| Input::new(Kind::Glob, pattern));
        let preloads = args
            .all("preload")
            .map(|name| Input::new(Kind::Module, name));
        patterns.chain(preloads).collect()
    },
    ..TOOL
};

/// The tools that this knows, by the name of the program.
pub fn find(binary: &str) -> Option<Tool> {
    Some(match binary {
        "node" => NODE,
        "tsx" => Tool {
            plugin: "tsx",
            strings: &[NODE_STRINGS, &["exclude", "ignore", "include", "tsconfig"]],
            adjust: without_watch,
            ..NODE
        },
        "oxnode" => Tool {
            plugin: "oxc-node",
            strings: &[NODE_STRINGS, &["exclude", "include", "tsconfig"]],
            adjust: without_watch,
            ..NODE
        },
        "ts-node" | "ts-node-cwd" | "ts-node-esm" | "ts-node-script" | "ts-node-transpile-only" => {
            Tool {
                plugin: "ts-node",
                strings: &[&[
                    "compiler",
                    "compilerOptions",
                    "cwd",
                    "dir",
                    "eval",
                    "experimentalSpecifierResolution",
                    "ignore",
                    "ignoreDiagnostics",
                    "project",
                    "scopeDir",
                    "transpiler",
                ]],
                aliases: &[
                    ("compiler", &["C"]),
                    ("compilerOptions", &["O", "compiler-options"]),
                    ("eval", &["e"]),
                    ("ignore", &["I"]),
                    ("ignoreDiagnostics", &["D", "ignore-diagnostics"]),
                    ("project", &["P"]),
                ],
                files: |args| match args.is_given("eval") {
                    true => &[],
                    false => &args.positionals[..args.positionals.len().min(1)],
                },
                others: |_, _| Vec::new(),
                ..NODE
            }
        }
        "ts-node-dev" | "tsnd" => Tool {
            plugin: "ts-node-dev",
            has_imports: true,
            booleans: &[
                "all-deps",
                "clear",
                "cls",
                "compiler-host",
                "debug",
                "dedupe",
                "deps",
                "emit",
                "error-recompile",
                "exec-check",
                "exit-child",
                "files",
                "fork",
                "log-error",
                "notify",
                "poll",
                "prefer-ts-exts",
                "pretty",
                "respawn",
                "rs",
                "scope",
                "script-mode",
                "skip-ignore",
                "skip-project",
                "transpile-only",
                "tree-kill",
            ],
            aliases: &[
                ("compiler-host", &["H"]),
                ("prefer-ts-exts", &["prefer-ts"]),
                ("script-mode", &["s"]),
                ("transpile-only", &["T"]),
            ],
            adjust: |args| {
                let mut previous = "";
                let mut kept = Vec::new();
                for arg in &args {
                    if arg != "--watch" && previous != "--watch" {
                        kept.push(arg.clone());
                    }
                    previous = arg;
                }
                kept
            },
            files: first_file,
            ..TOOL
        },
        "vite-node" => Tool {
            plugin: "vite-node",
            booleans: &["inspect", "script"],
            aliases: &[("watch", &["w"])],
            files: first_file,
            ..TOOL
        },
        "zx" => Tool {
            plugin: "zx",
            strings: &[&["eval"]],
            booleans: &["experimental", "help", "install", "repl", "version"],
            aliases: &[
                ("eval", &["e"]),
                ("help", &["h"]),
                ("install", &["i"]),
                ("version", &["v"]),
            ],
            stops_early: true,
            adjust: |args| {
                let is_install = |arg: &String| matches!(arg.as_str(), "--install" | "-i");
                let is_value = |index: usize| {
                    args[index] == "false" && index > 0 && is_install(&args[index - 1])
                };
                let indices = (0..args.len()).filter(|index| !is_value(*index));
                indices.map(|index| args[index].clone()).collect()
            },
            others: |args, _| {
                let has_other = ["repl", "eval", "help", "version"];
                let file = args.positionals.first();
                let file = file.filter(|_| !has_other.iter().any(|name| args.has(name)));
                file.into_iter()
                    .map(|file| Input::new(Kind::Module, file))
                    .collect()
            },
            ..TOOL
        },
        "nodemon" => Tool {
            plugin: "nodemon",
            has_imports: true,
            strings: &[&["exec"]],
            aliases: &[("exec", &["x"])],
            config: &["config"],
            starts: |args, _| Started::Script(args.all("exec").collect::<Vec<_>>().join(" ")),
            ..TOOL
        },
        "glob" => Tool {
            plugin: "glob",
            strings: &[&["cmd"]],
            aliases: &[("cmd", &["c"])],
            files: first_file,
            starts: |args, _| Started::Script(args.all("cmd").collect::<Vec<_>>().join(" ")),
            ..TOOL
        },
        "dotenv" | "dotenv-cli" => Tool {
            plugin: "dotenv",
            booleans: &["debug", "fast", "override"],
            aliases: &[("quiet", &["q"])],
            adjust: |mut args| {
                if args.first().is_some_and(|arg| arg == "run") {
                    args.remove(0);
                }
                args
            },
            starts: |args, all| command_from(args, all, 0),
            ..TOOL
        },
        "env-cmd" => Tool {
            plugin: "env-cmd",
            is_boolean_default: true,
            strings: &[&["environments", "file", "rc-file"]],
            aliases: &[
                ("environments", &["e"]),
                ("file", &["f"]),
                ("rc-file", &["r"]),
            ],
            starts: |args, all| match (command_from(args, all, 0), args.has("use-shell")) {
                (Started::Args(command), true) => Started::Script(command.join(" ")),
                (command, _) => command,
            },
            ..TOOL
        },
        "env" => Tool {
            plugin: "env",
            strings: &[&["chdir"]],
            booleans: &["debug", "ignore-environment"],
            aliases: &[
                ("chdir", &["C"]),
                ("debug", &["v"]),
                ("ignore-environment", &["i"]),
            ],
            stops_early: true,
            starts: |args, all| {
                let Started::Args(command) = command_from(args, all, 0) else {
                    return Started::Nothing;
                };
                let is_start = |arg: &String| !is_variable(arg) && !arg.starts_with("$(");
                let Some(start) = command.iter().position(is_start) else {
                    return Started::Nothing;
                };
                if args.has("chdir") {
                    return Started::Nothing;
                }
                let (variables, command) = command.split_at(start);
                let variables = variables.iter().filter(|arg| !arg.starts_with("$("));
                let variables = variables.map(|arg| quote_variable(arg));
                Started::Args(variables.chain(command.iter().cloned()).collect())
            },
            ..TOOL
        },
        "retry" | "retry-cli" => Tool {
            plugin: "retry-cli",
            booleans: &["help", "randomize"],
            aliases: &[
                ("factor", &["f"]),
                ("help", &["h"]),
                ("min-timeout", &["t"]),
                ("retries", &["n"]),
            ],
            starts: |args, all| command_from(args, all, 0),
            ..TOOL
        },
        "c8" => Tool {
            plugin: "c8",
            booleans: &[
                "100",
                "all",
                "allowExternal",
                "check-coverage",
                "clean",
                "exclude-after-remap",
                "exclude-node-modules",
                "experimental-monocart",
                "merge-async",
                "omit-relative",
                "per-file",
                "skip-full",
            ],
            starts: |args, all| match is_command(args, &["check-coverage", "report"]) {
                true => Started::Nothing,
                false => command_from(args, all, 0),
            },
            ..TOOL
        },
        "nyc" => Tool {
            plugin: "nyc",
            booleans: &[
                "all",
                "auto-wrap",
                "babel-cache",
                "cache",
                "check-coverage",
                "clean",
                "compact",
                "complete-copy",
                "delete",
                "eager",
                "es-modules",
                "exclude-after-remap",
                "exclude-node-modules",
                "exit-on-error",
                "hook-require",
                "hook-run-in-context",
                "hook-run-in-this-context",
                "in-place",
                "instrument",
                "per-file",
                "preserve-comments",
                "produce-source-map",
                "show-process-tree",
                "silent",
                "skip-empty",
                "skip-full",
                "source-map",
                "use-spawn-wrap",
            ],
            aliases: &[("all", &["a"]), ("cache", &["c"]), ("silent", &["s"])],
            starts: |args, all| match is_command(
                args,
                &["check-coverage", "instrument", "merge", "report"],
            ) {
                true => Started::Nothing,
                false => command_from(args, all, 0),
            },
            ..TOOL
        },
        "nx" => Tool {
            plugin: "nx",
            starts: |args, _| match is_command(args, &["exec"]) {
                true => Started::Args([&args.positionals[1..], &args.rest].concat()),
                false => Started::Nothing,
            },
            ..TOOL
        },
        "sst" => Tool {
            plugin: "sst",
            booleans: &["print-logs", "script"],
            config: &["config"],
            starts: |args, all| {
                if is_command(args, &["dev", "shell"]) {
                    return command_from(args, all, 1);
                }
                match command_from(args, all, 1) {
                    Started::Args(command) if is_command(args, &["bind", "env"]) => {
                        Started::Script(command.join(" "))
                    }
                    _ => Started::Nothing,
                }
            },
            ..TOOL
        },
        "cdk" => Tool {
            plugin: "aws-cdk",
            strings: &[&["app"]],
            aliases: &[("app", &["a"])],
            others: |args, context| {
                // Otherwise it's a directory, or a file to run.
                let is_command = |app: &&str| app.contains(' ') && !special::is_dir(context, app);
                let command = args.all("app").last().filter(is_command);
                command.map_or_else(Vec::new, |app| context.run(&[raw(app)]))
            },
            ..TOOL
        },
        "firebase" | "firebase-tools" => Tool {
            plugin: "firebase",
            booleans: &["debug", "interactive", "json", "non-interactive", "ui"],
            aliases: &[("interactive", &["i"]), ("json", &["j"])],
            starts: |args, _| match args.positionals.as_slice() {
                [command, script, ..] if command == "emulators:exec" => {
                    Started::Script(script.clone())
                }
                _ => Started::Nothing,
            },
            ..TOOL
        },
        "server-test" | "start-server-and-test" | "start-test" => Tool {
            plugin: "start-server-and-test",
            starts: |args, _| {
                let args = args.positionals.iter().chain(&args.rest);
                let scripts = args.filter(|arg| arg.contains(' ')).cloned();
                Started::Script(scripts.collect::<Vec<_>>().join("\n"))
            },
            ..TOOL
        },
        "varlock" => Tool {
            plugin: "varlock",
            strings: &[&["path", "env"]],
            aliases: &[("path", &["p"])],
            starts: |args, _| match is_command(args, &["run"]) {
                true => Started::Args(args.rest.clone()),
                false => Started::Nothing,
            },
            ..TOOL
        },
        "ava" => Tool {
            plugin: "ava",
            strings: &[&["node-arguments"]],
            config: &["config"],
            starts: |args, _| match args.get("node-arguments") {
                Some(args) => Started::Script(format!("node {args}")),
                None => Started::Nothing,
            },
            ..TOOL
        },
        _ => return special::find(binary).or_else(|| find_configured(binary)),
    })
}

/// Tools that this only knows the configuration of.
fn find_configured(binary: &str) -> Option<Tool> {
    let (plugin, tool) = match binary {
        "cspell"
        | "electron-vite"
        | "jest"
        | "lint-staged"
        | "mikro-orm"
        | "node-modules-inspector"
        | "orval"
        | "oxfmt"
        | "purgecss"
        | "release-it"
        | "rolldown"
        | "rslint"
        | "rspack"
        | "rspress"
        | "steiger"
        | "stencil"
        | "tauri"
        | "unocss"
        | "wrangler"
        | "wxt" => (binary, CONFIGURED),
        "depcruise" | "dependency-cruise" | "dependency-cruiser" | "depcruise-baseline" => {
            ("dependency-cruiser", CONFIGURED)
        }
        "i18next" => ("i18next-parser", CONFIGURED),
        "panda" | "pandacss" => ("panda-css", CONFIGURED),
        "drizzle-kit" => ("drizzle", with_config(&["config"])),
        "eleventy" | "@11ty/eleventy" => ("eleventy", with_config(&["config"])),
        "hardhat" | "lingui" | "lunaria" | "svgo" => (binary, with_config(&["config"])),
        "buf" => (binary, with_config(&["template"])),
        "ember-template-lint" => (binary, with_config(&["config-path"])),
        "kysely-codegen" => (binary, with_config(&["config-file"])),
        "swc" | "swcx" => ("swc", with_config(&["config-file"])),
        "plop" => (binary, with_config(&["plopfile"])),
        "cypress" => (
            binary,
            Tool {
                aliases: &[("config-file", &["C"])],
                ..with_config(&["config-file"])
            },
        ),
        "openapi-ts" | "@hey-api/openapi-ts" => (
            "openapi-ts",
            Tool {
                aliases: &[("file", &["f"])],
                ..with_config(&["file"])
            },
        ),
        _ => return None,
    };
    // Any program has a name, but the table only lists known ones.
    let plugin = PLUGINS.iter().find(|name| **name == plugin)?;
    Some(Tool { plugin, ..tool })
}

const fn with_config(config: &'static [&'static str]) -> Tool {
    Tool { config, ..TOOL }
}

const PLUGINS: &[&str] = &[
    "buf",
    "cspell",
    "cypress",
    "dependency-cruiser",
    "drizzle",
    "electron-vite",
    "eleventy",
    "ember-template-lint",
    "hardhat",
    "i18next-parser",
    "jest",
    "kysely-codegen",
    "lingui",
    "lint-staged",
    "lunaria",
    "mikro-orm",
    "node-modules-inspector",
    "openapi-ts",
    "orval",
    "oxfmt",
    "panda-css",
    "plop",
    "purgecss",
    "release-it",
    "rolldown",
    "rslint",
    "rspack",
    "rspress",
    "steiger",
    "stencil",
    "svgo",
    "swc",
    "tauri",
    "unocss",
    "wrangler",
    "wxt",
];

impl Tool {
    fn parse(&self, words: &[Word]) -> (Args, Vec<String>) {
        let values = words.iter().map(|word| word.value.clone()).collect();
        let values = (self.adjust)(values);
        let mut strings = self.strings.concat();
        strings.extend(self.config);
        strings.extend(self.modules);
        let mut booleans = self.booleans.to_vec();
        let mut aliases = self.aliases.to_vec();
        if !self.is_boolean_default {
            booleans.extend(["quiet", "verbose", "watch"]);
        }
        if self.has_imports {
            strings.push("import");
            aliases.push(("import", &["r", "experimental-loader", "require", "loader"]));
        }
        let all: Vec<&str> = values.iter().map(String::as_str).collect();
        let options = Options {
            strings: &strings,
            booleans: &booleans,
            is_boolean_default: self.is_boolean_default,
            aliases: &aliases,
            keeps_rest: true,
            stops_early: self.stops_early,
        };
        (args::parse(&all, options), values)
    }

    /// The command that this starts.
    pub fn command(&self, words: &[Word]) -> Vec<Word> {
        let (args, values) = self.parse(words);
        self.started(&args, &values, words)
    }

    fn started(&self, args: &Args, values: &[String], words: &[Word]) -> Vec<Word> {
        match (self.starts)(args, values) {
            Started::Args(command) => to_words(&command, words),
            Started::Script(script) if !script.is_empty() => vec![raw(&script)],
            _ => Vec::new(),
        }
    }

    pub fn resolve(&self, binary: &str, words: &[Word], context: &Context) -> Vec<Input> {
        let (args, values) = self.parse(words);
        let dir = context.known_dir();
        let mut inputs = vec![context.binary(binary).at(dir.clone())];
        let files = (self.files)(&args).iter();
        let files = files.filter(|file| self.plugin != "node" || !file.starts_with('-'));
        inputs.extend(files.map(|file| match file {
            _ if is_glob(file) => Input::new(Kind::Glob, file),
            _ if file.contains("node_modules/.bin/") => {
                Input::new(Kind::Binary, extract_binary(file))
            }
            _ => Input::new(Kind::File, file).optional(true),
        }));
        let module = |name: &str| Input::new(Kind::Module, name);
        let modules = self.modules.iter().flat_map(|name| args.all(name));
        inputs.extend(modules.map(module));
        if self.has_imports {
            inputs.extend(args.all("import").map(module));
        }
        inputs.extend(context.run(&self.started(&args, &values, words)));
        let config = self.config.iter().flat_map(|name| args.all(name));
        inputs
            .extend(config.map(|file| Input::new(Kind::Config(self.plugin), file).at(dir.clone())));
        inputs.extend((self.others)(&args, context));
        inputs
    }
}

/// Finds the words for arguments, since those have their quotes.
fn to_words(args: &[String], words: &[Word]) -> Vec<Word> {
    let mut rest = words;
    let words = args.iter().map(
        |arg| match rest.iter().position(|word| word.value == *arg) {
            Some(index) => {
                let word = rest[index].clone();
                rest = &rest[index + 1..];
                word
            }
            None => raw(arg),
        },
    );
    words.collect()
}
