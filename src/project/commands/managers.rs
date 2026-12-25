//! Package managers start scripts, installed programs, and packages.

use std::path::Path;

use crate::project::{
    args::Options, config::EXTENSIONS, path::join, shell::Word, tools::arguments,
};

use super::{
    after, extract_binary, is_internal, is_valid_binary, parse, raw, without_version, Context,
    Input, Kind,
};

pub fn is_manager(binary: &str) -> bool {
    matches!(
        binary,
        "bun"
            | "bunx"
            | "nub"
            | "nubx"
            | "npm"
            | "npx"
            | "pnpm"
            | "pn"
            | "pnpx"
            | "pnx"
            | "vp"
            | "yarn"
    )
}

pub fn resolve(binary: &str, words: &[Word], context: &Context) -> Option<Vec<Input>> {
    Some(match binary {
        "bun" => bun(words, context),
        "bunx" | "nubx" => bunx(words, context),
        "nub" => nub(words, context),
        "npm" => npm(words, context),
        "npx" => npx(words, context),
        "pnpm" | "pn" => pnpm(words, context),
        "pnpx" | "pnx" => pnpx(words, context),
        "vp" => vp(words, context),
        "yarn" => yarn(words, context),
        "find" => find(words, context),
        _ => return None,
    })
}

const NPM: Options = Options {
    strings: &[],
    booleans: &[
        "color",
        "d",
        "dangerously-allow-all-scripts",
        "dd",
        "ddd",
        "force",
        "global",
        "ignore-scripts",
        "include-workspace-root",
        "legacy-peer-deps",
        "no",
        "offline",
        "prefer-offline",
        "prefer-online",
        "progress",
        "quiet",
        "silent",
        "strict-allow-scripts",
        "timing",
        "verbose",
        "workspaces",
        "yes",
    ],
    is_boolean_default: false,
    aliases: &[],
    keeps_rest: false,
    stops_early: false,
};

fn package(name: &str) -> Input {
    Input::new(Kind::Package, without_version(name)).optional(true)
}

/// All words but the first one that equals `value`.
fn without(words: &[Word], value: &str) -> Vec<Word> {
    let words = words.iter().filter(|word| word.value != value);
    words.cloned().collect()
}

fn pick(words: &[Word], positions: &[usize]) -> Vec<Word> {
    positions
        .iter()
        .map(|index| words[*index].clone())
        .collect()
}

/// The arguments for a script, without the `--` that they can start with.
fn forwarded(words: &[Word], from: &str) -> Vec<Word> {
    without(after(words, from, false), "--")
}

fn set_dir(inputs: &mut [Input], dir: &str) {
    for input in inputs {
        input.dir.get_or_insert_with(|| dir.to_string());
    }
}

/// The file that `./name` means.
fn find_file(path: &str) -> Option<String> {
    if Path::new(path).is_file() {
        return Some(path.to_string());
    }
    let paths = [path.to_string(), join(path, "index")];
    let mut paths = paths.iter().flat_map(|path| {
        let extensions = EXTENSIONS.iter();
        extensions.map(move |extension| format!("{path}{extension}"))
    });
    paths.find(|path| Path::new(path).is_file())
}

fn find(words: &[Word], context: &Context) -> Vec<Input> {
    let mut inputs = vec![context.binary("find")];
    let is_start = |word: &Word| matches!(word.value.as_str(), "-exec" | "-execdir");
    if let Some(start) = words.iter().position(is_start) {
        let is_end = |word: &&Word| matches!(word.value.as_str(), ";" | "\\;" | "+");
        let command = words[start + 1..].iter().take_while(|word| !is_end(word));
        let command: Vec<Word> = command.filter(|word| word.value != "{}").cloned().collect();
        inputs.extend(context.run(&command));
    }
    inputs
}

fn npm(words: &[Word], context: &Context) -> Vec<Input> {
    let args = parse(
        words,
        Options {
            strings: &["package", "call"],
            booleans: &[NPM.booleans, &["parseable"]].concat(),
            aliases: &[&NPM_ALIASES[..], &[("parseable", &["p"]), ("call", &["c"])]].concat(),
            keeps_rest: true,
            ..NPM
        },
    );
    let positionals = &args.positionals;
    let command = positionals.first().map_or("", String::as_str);
    let separator = words.iter().position(|word| word.value == "--");
    if matches!(command, "exec" | "x") {
        let packages = args.all("package").map(|name| match is_internal(name) {
            true => Input::new(Kind::Module, name)
                .optional(true)
                .at(Some(context.dir.clone())),
            false => package(name),
        });
        let mut packages: Vec<Input> = packages.collect();
        let has_packages = !packages.is_empty();
        if let Some(call) = args.get("call") {
            return match has_packages {
                true => packages,
                false => context.run(&[raw(call)]),
            };
        }
        let mut command = pick(words, &args.positions[1..]);
        command.extend(
            separator
                .iter()
                .flat_map(|index| &words[index + 1..])
                .cloned(),
        );
        let Some(name) = command.first().map(|word| word.value.clone()) else {
            return packages;
        };
        let own = &words[..separator.unwrap_or(words.len())];
        let is_installed = args.has("no")
            || own
                .iter()
                .any(|word| matches!(word.value.as_str(), "--yes=false" | "--no-yes"));
        let is_optional = has_packages || !is_installed;
        let is_package = !has_packages && name.contains('@') && !is_internal(&name);
        let as_package = || Input::new(Kind::Package, without_version(&name)).optional(is_optional);
        if is_package && name.starts_with('@') {
            return vec![as_package()];
        }
        let mut inputs = context.run(&command);
        let binary = extract_binary(&name);
        match inputs.first_mut() {
            Some(first) if first.kind == Kind::Binary && first.name == binary => {
                if is_package {
                    *first = as_package();
                } else {
                    first.is_optional |= is_optional;
                }
            }
            _ if is_package => inputs.insert(0, as_package()),
            _ if !is_internal(&name) && !name.contains('/') && is_valid_binary(&name) => {
                inputs.insert(0, Input::new(Kind::Binary, binary).optional(is_optional));
            }
            _ => {}
        }
        packages.append(&mut inputs);
        return packages;
    }

    let is_run = matches!(command, "run" | "run-script" | "rum" | "urn");
    let name = match command {
        _ if is_run => positionals.get(1).map_or("", String::as_str),
        "start" | "stop" | "restart" | "test" => command,
        "t" | "tst" => "test",
        _ => "",
    };
    if context.script(name).is_none() {
        return Vec::new();
    }
    let mut script_args = pick(words, &args.positions[if is_run { 2 } else { 1 }..]);
    script_args.extend(forwarded(words, "--"));
    context
        .expand(name, &script_args)
        .unwrap_or_else(|| run_rest(words, !args.rest.is_empty(), context))
}

/// What comes after `--` can be a command itself.
fn run_rest(words: &[Word], has_rest: bool, context: &Context) -> Vec<Input> {
    match has_rest {
        true => context.run_as(&forwarded(words, "--"), true),
        false => Vec::new(),
    }
}

const NPM_ALIASES: [(&str, &[&str]); 7] = [
    ("force", &["f"]),
    ("global", &["g"]),
    ("include-workspace-root", &["iwr"]),
    ("quiet", &["q"]),
    ("silent", &["s"]),
    ("workspaces", &["ws"]),
    ("yes", &["y"]),
];

fn npx(words: &[Word], context: &Context) -> Vec<Input> {
    let aliases = [&NPM_ALIASES[..], &[("package", &["p"]), ("call", &["c"])]].concat();
    let options = Options {
        aliases: &aliases,
        ..NPM
    };
    let args = parse(words, options);
    let start = args.positions.first().copied().unwrap_or(words.len());
    // What comes after the command is not for npx.
    let own = parse(&words[..start], options);
    let to_package = |name: &str, is_optional: bool| match is_internal(name) {
        true => Input::new(Kind::Module, name)
            .optional(is_optional)
            .at(Some(context.dir.clone())),
        false => Input::new(Kind::Package, name).optional(is_optional),
    };

    let mut inputs = Vec::new();
    let mut started = Vec::new();
    if let Some(name) = args.positionals.first() {
        let is_installed = words[..start].iter().any(|word| {
            let value = word.value.as_str();
            matches!(value, "--no" | "--no-install" | "--yes=false" | "--no-yes")
        });
        let is_binary = !name.contains('@') && !is_internal(name);
        inputs.push(match is_binary {
            true => Input::new(Kind::Binary, name).optional(!is_installed),
            false => to_package(without_version(name), !is_installed),
        });
        started = context.run(after(words, name, true));
        remove_outer(&mut started, &extract_binary(name));
    }
    let packages = own.all("package").map(without_version);
    inputs.extend(packages.map(|name| to_package(name, true)));
    if let Some(call) = own.get("call") {
        inputs.extend(context.run(&[raw(call)]));
    }
    inputs.append(&mut started);
    inputs
}

fn remove_outer(inputs: &mut Vec<Input>, binary: &str) {
    if inputs.first().is_some_and(|input| input.name == binary) {
        inputs.remove(0);
    }
}

fn bunx(words: &[Word], context: &Context) -> Vec<Input> {
    let options = Options {
        booleans: &["bun"],
        aliases: &[("package", &["p"])],
        ..Options::default()
    };
    let args = parse(words, options);
    let mut inputs = Vec::new();
    let name = args.positionals.first();
    if let Some(name) = name {
        inputs.push(match name.contains('@') || is_internal(name) {
            true => package(name),
            false => Input::new(Kind::Binary, name).optional(true),
        });
    }
    if !args.has("yes") {
        inputs.extend(args.all("package").map(package));
    }
    if let Some(script) = args.get("shell-mode") {
        inputs.extend(context.run(&[raw(script)]));
    }
    if let Some(name) = name {
        inputs.extend(context.run(after(words, name, true)).into_iter().skip(1));
    }
    inputs
}

const BUN_COMMANDS: &[&str] = &[
    "add",
    "audit",
    "auth",
    "build",
    "c",
    "check",
    "ci",
    "cloud",
    "completions",
    "config",
    "create",
    "dedupe",
    "deploy",
    "discord",
    "exec",
    "feedback",
    "fmt",
    "fuzzilli",
    "getcompletes",
    "help",
    "i",
    "info",
    "init",
    "install",
    "link",
    "list",
    "login",
    "logout",
    "outdated",
    "patch",
    "patch-commit",
    "pm",
    "prune",
    "publish",
    "r",
    "remove",
    "repl",
    "rm",
    "run",
    "test",
    "unlink",
    "uninstall",
    "update",
    "upgrade",
    "use",
    "whoami",
    "why",
    "x",
];

fn bun(words: &[Word], context: &Context) -> Vec<Input> {
    let args = parse(
        words,
        Options {
            strings: &["cwd"],
            booleans: &[
                "bun",
                "hot",
                "if-present",
                "minify",
                "production",
                "silent",
                "smol",
                "watch",
            ],
            aliases: &[("bun", &["b"])],
            ..Options::default()
        },
    );
    let mut inputs = vec![context.binary("bun")];
    let positionals = &args.positionals;
    let command = positionals.first().map_or("", String::as_str);
    let is_run = command == "run";
    if command == "x" {
        inputs.extend(bunx(&without(words, "x"), context));
        return inputs;
    }
    let name = match is_run {
        true => positionals.get(1).map_or("", String::as_str),
        false => command,
    };
    if !matches!(command, "build" | "test") && context.script(name).is_some() {
        inputs.extend(
            context
                .expand(name, &forwarded(words, name))
                .unwrap_or_default(),
        );
        return inputs;
    }

    let dir = args.get("cwd").map(|dir| join(&context.dir, dir));
    let own_dir = dir.as_ref().unwrap_or(&context.dir);
    let preloads = |end: usize, dir: &Option<String>| -> Vec<Input> {
        let options = Options {
            strings: &["preload"],
            aliases: &[("preload", &["r", "require", "import"])],
            ..Options::default()
        };
        let args = parse(&words[..end], options);
        let modules = args.all("preload");
        let modules = modules.map(|name| Input::new(Kind::Module, name).at(dir.clone()));
        modules.collect()
    };
    match command {
        "build" => {
            let pages = positionals.iter().filter(|page| page.ends_with(".html"));
            inputs.extend(pages.map(|page| {
                let kind = match arguments::is_glob(page) {
                    true => Kind::Glob,
                    false => Kind::File,
                };
                Input::new(kind, page)
                    .production()
                    .at(Some(own_dir.clone()))
            }));
        }
        "test" => {
            let start = args.positions[0];
            let mut found = arguments::BUN_TEST.resolve("bun", &words[start + 1..], context);
            found.remove(0);
            found.extend(preloads(start, &None));
            if dir.is_some() {
                set_dir(&mut found, own_dir);
            }
            inputs.append(&mut found);
        }
        _ if !is_run && BUN_COMMANDS.contains(&command) || name.is_empty() => {}
        _ => {
            let start = args.positions[usize::from(is_run)];
            if let Some(file) = find_file(&join(own_dir, name)) {
                inputs.push(Input::new(Kind::File, file).optional(true));
                inputs.extend(preloads(start, &dir));
            } else if is_run {
                inputs.push(Input::new(Kind::Binary, name).optional(true).at(dir));
            } else if let Some(dir) = dir {
                inputs.extend(context.in_dir(&dir).run(words));
            } else {
                inputs.extend(context.run(&words[start..]));
            }
        }
    }
    inputs
}

const NUB_COMMANDS: &[&str] = &[
    "add",
    "approve-builds",
    "audit",
    "ci",
    "create",
    "init",
    "install",
    "link",
    "node",
    "outdated",
    "pm",
    "publish",
    "remove",
    "unlink",
    "update",
    "why",
];

fn nub(words: &[Word], context: &Context) -> Vec<Input> {
    let args = parse(
        words,
        Options {
            strings: &["filter"],
            booleans: &["recursive"],
            aliases: &[("recursive", &["r"])],
            ..Options::default()
        },
    );
    let mut inputs = vec![context.binary("nub")];
    let command = args.positionals.first().map_or("", String::as_str);
    if matches!(command, "x" | "dlx" | "exec") {
        inputs.extend(bunx(&without(words, command), context));
    } else if args.has("recursive") || args.has("filter") {
    } else if matches!(command, "run" | "watch") {
        let script = args.positionals.get(1);
        let script = script.filter(|script| context.script(script).is_none());
        let file = script.and_then(|script| find_file(&join(&context.dir, script)));
        inputs.extend(file.map(|file| Input::new(Kind::File, file).optional(true)));
    } else if !NUB_COMMANDS.contains(&command) && context.script(command).is_none() {
        let mut words = words.to_vec();
        words.insert(0, raw("node"));
        inputs.extend(context.run(&words));
    }
    inputs
}

const PNPM_COMMANDS: &[&str] = &[
    "add",
    "approve-builds",
    "audit",
    "bin",
    "cache",
    "cat-file",
    "cat-index",
    "ci",
    "clean-install",
    "clean",
    "config",
    "create",
    "dedupe",
    "deploy",
    "dlx",
    "docs",
    "doctor",
    "env",
    "fetch",
    "find-hash",
    "home",
    "i",
    "ic",
    "ignored-builds",
    "import",
    "info",
    "init",
    "install-clean",
    "install-test",
    "install",
    "it",
    "la",
    "licenses",
    "link",
    "list",
    "ll",
    "ln",
    "login",
    "logout",
    "ls",
    "outdated",
    "pack-app",
    "pack",
    "patch-commit",
    "patch-remove",
    "patch",
    "peers",
    "ping",
    "pkg",
    "pm",
    "prepare",
    "prune",
    "publish",
    "purge",
    "rb",
    "rebuild",
    "remove",
    "rm",
    "root",
    "rt",
    "run",
    "runtime",
    "sbom",
    "self-update",
    "server",
    "setup",
    "stage",
    "start",
    "store",
    "t",
    "test",
    "token",
    "tst",
    "un",
    "uninstall",
    "unlink",
    "up",
    "update",
    "upgrade",
    "version",
    "view",
    "why",
    "with",
];

const PNPM: Options = Options {
    strings: &["dir"],
    booleans: &[
        "aggregate-output",
        "if-present",
        "parallel",
        "recursive",
        "reverse",
        "shell-mode",
        "silent",
        "stream",
        "workspace-root",
    ],
    is_boolean_default: false,
    aliases: &[
        ("recursive", &["r"]),
        ("silent", &["s"]),
        ("shell-mode", &["c"]),
        ("filter", &["F"]),
        ("dir", &["C"]),
        ("workspace-root", &["w"]),
    ],
    keeps_rest: true,
    stops_early: false,
};

fn pnpm(words: &[Word], context: &Context) -> Vec<Input> {
    let args = parse(words, PNPM);
    let positionals = &args.positionals;
    let command = positionals.first().map_or("", String::as_str);
    let position = |index: usize| args.positions.get(index).copied().unwrap_or(words.len());
    if command == "dlx" {
        let mut words = words.to_vec();
        words.remove(position(0));
        return pnpx(&words, context);
    }
    if matches!(command, "recursive" | "multi" | "m") {
        return pnpm(&forwarded(words, command), context);
    }

    let is_run = matches!(command, "run" | "run-script");
    let name = match command {
        "t" | "tst" => "test",
        command => command,
    };
    let end = match command {
        _ if is_run => position(1),
        _ if name == "test" || !PNPM_COMMANDS.contains(&command) => position(0),
        _ => words.len(),
    };
    let own = parse(&words[..end], PNPM);
    if own.has("filter") && !own.has("recursive") {
        return Vec::new();
    }
    let is_root = own.has("workspace-root");
    let start = |index: usize| {
        let words = words.get(index..).unwrap_or_default();
        let script = match words {
            [word] => vec![raw(&word.value)],
            words => words.to_vec(),
        };
        let dir = match own.get("dir") {
            _ if is_root => context.root.to_string(),
            Some(dir) => join(&context.dir, dir),
            None => return context.run(&script),
        };
        let mut inputs = context.in_dir(&dir).run(&script);
        set_dir(&mut inputs, &dir);
        inputs
    };
    if command == "exec" {
        let index = position(0) + 1;
        let has_separator = words.get(index).is_some_and(|word| word.value == "--");
        return start(index + usize::from(has_separator));
    }

    let mut target = context.clone();
    if is_root {
        target.dir = context.root.to_string();
        target.manifest_dir = None;
        target.manifest = (context.find_manifest)(context.root).unwrap_or(context.manifest);
    }
    let script = match is_run {
        true => positionals.get(1).map_or("", String::as_str),
        false => name,
    };
    let word = if is_run { script } else { command };
    let rest = || run_rest(words, !args.rest.is_empty(), context);
    if target.script(script).is_some() {
        let Some(mut inputs) = target.expand(script, &forwarded(words, word)) else {
            return rest();
        };
        if is_root {
            set_dir(&mut inputs, context.root);
        }
        return inputs;
    }
    if is_run || PNPM_COMMANDS.contains(&command) {
        return rest();
    }
    match command {
        "" => Vec::new(),
        _ => start(position(0)),
    }
}

/// The package, and the catalog that `package@catalog:name` refers to.
fn package_in_catalog(name: &str) -> Vec<Input> {
    let mut inputs = vec![package(name)];
    if let Some((package, catalog)) = name.rsplit_once("@catalog:") {
        let catalog = if catalog.is_empty() {
            "default"
        } else {
            catalog
        };
        inputs.push(Input::new(Kind::Catalog(catalog.to_string()), package));
    }
    inputs
}

fn pnpx(words: &[Word], context: &Context) -> Vec<Input> {
    let options = Options {
        booleans: &["silent", "workspace-root"],
        aliases: &[
            ("package", &["p"]),
            ("shell-mode", &["c"]),
            ("dir", &["C"]),
            ("workspace-root", &["w"]),
        ],
        ..Options::default()
    };
    let args = parse(words, options);
    let start = args.positions.first().copied().unwrap_or(words.len());
    let own = parse(&words[..start], options);
    let name = args.positionals.first();
    let mut inputs: Vec<Input> = name
        .into_iter()
        .flat_map(|name| package_in_catalog(name))
        .collect();
    if !own.has("yes") {
        inputs.extend(own.all("package").flat_map(package_in_catalog));
    }
    if let Some(script) = own.get("shell-mode") {
        inputs.extend(context.run(&[raw(script)]));
    }
    if let Some(name) = name.filter(|_| !own.has("dir")) {
        let binary = extract_binary(name);
        let mut command = vec![raw(&binary)];
        command.extend_from_slice(&words[start + 1..]);
        let mut started = context.run(&command);
        remove_outer(&mut started, &binary);
        inputs.append(&mut started);
    }
    inputs
}

const VP: Options = Options {
    strings: &["filter"],
    booleans: &[
        "fail-if-no-match",
        "parallel",
        "recursive",
        "report-summary",
        "reverse",
        "shell-mode",
        "transitive",
        "workspace-root",
    ],
    is_boolean_default: false,
    aliases: &[
        ("filter", &["F"]),
        ("recursive", &["r"]),
        ("shell-mode", &["c"]),
        ("transitive", &["t"]),
        ("workspace-root", &["w"]),
    ],
    keeps_rest: false,
    stops_early: false,
};

fn vp(words: &[Word], context: &Context) -> Vec<Input> {
    let mut inputs = vec![context.binary("vp")];
    let first = words.first().map_or("", |word| &word.value);
    let (dir, words) = match first.strip_prefix("-C") {
        Some("") => (words.get(1).map(|word| word.value.as_str()), words.get(2..)),
        Some(dir) => (Some(dir.strip_prefix('=').unwrap_or(dir)), words.get(1..)),
        None => (None, Some(words)),
    };
    let words = words.unwrap_or_default();
    let tool = match (dir, first) {
        (None, "build" | "dev" | "preview") => "vite",
        (None, "fmt") => "oxfmt",
        (None, "lint") => "oxlint",
        (None, "test") => "vitest",
        (None, "pack") => "tsdown",
        _ => "",
    };
    if let Some(tool) = arguments::find(tool) {
        let words = &words[usize::from(first == "pack")..];
        let found = tool.resolve("vp", words, context).into_iter().skip(1);
        inputs.extend(
            found.filter(|input| first != "pack" || !matches!(input.kind, Kind::Config(_))),
        );
        return inputs;
    }

    let args = parse(words, VP);
    let (Some("exec"), [exec, start, ..]) = (
        args.positionals.first().map(String::as_str),
        &args.positions[..],
    ) else {
        return inputs;
    };
    let own = parse(&words[exec + 1..*start], VP);
    if own.has("filter") {
        return inputs;
    }
    let dir = match own.has("workspace-root") {
        true => Some(context.root.to_string()),
        false => dir.map(|dir| join(&context.dir, dir)),
    };
    let command = words[*start..]
        .iter()
        .map(|word| match own.has("shell-mode") {
            true => raw(&word.value),
            false => word.clone(),
        });
    let command: Vec<Word> = command.collect();
    inputs.extend(match dir {
        Some(dir) => {
            let mut found = context.in_dir(&dir).run(&command);
            set_dir(&mut found, &dir);
            found
        }
        None => context.run(&command),
    });
    inputs
}

const YARN_COMMANDS: &[&str] = &[
    "add",
    "bin",
    "cache",
    "config",
    "constraints",
    "dedupe",
    "dlx",
    "explain",
    "global",
    "info",
    "init",
    "install",
    "link",
    "pack",
    "patch-commit",
    "patch",
    "plugin",
    "publish",
    "rebuild",
    "remove",
    "search",
    "set",
    "stage",
    "unlink",
    "unplug",
    "up",
    "upgrade-interactive",
    "upgrade",
    "version",
    "why",
    "workspace",
    "workspaces",
];

fn yarn(words: &[Word], context: &Context) -> Vec<Input> {
    let options = Options {
        strings: &["cwd"],
        booleans: &[
            "binaries-only",
            "inspect",
            "inspect-brk",
            "silent",
            "top-level",
        ],
        aliases: &[
            ("binaries-only", &["B"]),
            ("silent", &["s"]),
            ("top-level", &["T"]),
        ],
        keeps_rest: true,
        ..Options::default()
    };
    let args = parse(words, options);
    let positional = |index: usize| args.positionals.get(index).map_or("", String::as_str);
    let position = |index: usize| args.positions.get(index).copied().unwrap_or(words.len());
    let (command, binary) = (positional(0), positional(1));
    if command.is_empty() {
        return Vec::new();
    }
    let own = parse(&words[..position(usize::from(command == "run"))], options);
    let given_dir = own.get("cwd").map(|dir| join(&context.dir, dir));
    let dir = match own.has("top-level") {
        true => Some(context.root.to_string()),
        false => given_dir.clone(),
    };
    let in_dir = |dir: &Option<String>| match dir {
        Some(dir) => context.in_dir(dir),
        None => context.clone(),
    };
    let expand = |name: &str| {
        let mut target = in_dir(&dir);
        if let Some(dir) = &dir {
            target.manifest_dir = None;
            target.manifest = (context.find_manifest)(dir).unwrap_or(context.manifest);
        }
        target.script(name)?;
        let inputs = target.expand(name, &forwarded(words, name));
        Some(inputs.unwrap_or_else(|| run_rest(words, !args.rest.is_empty(), context)))
    };
    match command {
        "run" => {
            if let Some(inputs) = (!own.has("binaries-only"))
                .then(|| expand(binary))
                .flatten()
            {
                return inputs;
            }
            let mut inputs = in_dir(&given_dir).run(after(words, binary, true));
            for input in &mut inputs {
                if input.kind == Kind::Binary && input.name == binary {
                    input.is_optional = true;
                    if dir.is_some() {
                        input.dir.clone_from(&dir);
                    }
                }
            }
            return inputs;
        }
        "node" => return context.run(&words[position(0)..]),
        "dlx" => return yarn_dlx(&without(words, "dlx"), context),
        _ => {}
    }
    if let Some(inputs) = expand(command) {
        return inputs;
    }
    if YARN_COMMANDS.contains(&command) {
        return run_rest(words, !args.rest.is_empty(), context);
    }
    let target = in_dir(&dir);
    if command != "exec" {
        return target.run(after(words, command, true));
    }
    let command = match binary {
        "" => after(words, "--", false),
        binary => after(words, binary, true),
    };
    match command {
        [script] => target.run(&[raw(&script.value)]),
        command => target.run(command),
    }
}

fn yarn_dlx(words: &[Word], context: &Context) -> Vec<Input> {
    let options = Options {
        booleans: &["quiet"],
        aliases: &[("package", &["p"]), ("quiet", &["q"])],
        ..Options::default()
    };
    let args = parse(words, options);
    let mut inputs = Vec::new();
    if !args.has("yes") {
        inputs.extend(args.all("package").map(package));
    }
    inputs.extend(context.run(&pick(words, &args.positions)));
    for input in &mut inputs {
        input.is_optional |= matches!(input.kind, Kind::Binary | Kind::Package);
    }
    inputs
}
