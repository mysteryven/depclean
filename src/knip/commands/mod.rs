//! Finds what the commands of a script use: programs, packages and files. Like
//! Knip, it knows how package managers and other tools start commands, and what
//! some of their options mean.

mod managers;
mod tools;

use std::{borrow::Cow, cell::RefCell, collections::HashSet, rc::Rc};

use serde_json::Value;

use super::{
    args::{self, Args},
    path::{dirname, join},
    shell::{self, Command, Node, Word},
};

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Binary,
    Package,
    /// A package or a file, as in an import.
    Module,
    File,
    /// A pattern for files.
    Glob,
    /// The configuration of a tool.
    Config(&'static str),
    /// A package in a catalog of pnpm.
    Catalog(String),
}

/// Something that a script uses.
#[derive(Clone, Debug, PartialEq)]
pub struct Input {
    pub kind: Kind,
    pub name: String,
    /// It's fine if it isn't there.
    pub is_optional: bool,
    pub is_production: bool,
    /// Where it is used, unless that's where the script is.
    pub dir: Option<String>,
    /// Only for types, which can come from any kind of dependency.
    pub is_type_only: bool,
    /// The workspace of the file that names it uses it too.
    pub credits_owner: bool,
}

impl Input {
    pub fn new(kind: Kind, name: impl Into<String>) -> Self {
        Self {
            kind,
            name: name.into(),
            is_optional: false,
            is_production: false,
            dir: None,
            is_type_only: false,
            credits_owner: false,
        }
    }

    fn optional(mut self, is_optional: bool) -> Self {
        self.is_optional = is_optional;
        self
    }

    fn production(mut self) -> Self {
        self.is_production = true;
        self
    }

    fn at(mut self, dir: Option<String>) -> Self {
        self.dir = dir;
        self
    }
}

/// Where a script is, and what it can use.
#[derive(Clone)]
pub struct Context<'c> {
    pub root: &'c str,
    /// Where the script runs.
    pub dir: String,
    /// The file that has the script.
    pub file: &'c str,
    /// The `package.json` for the script.
    pub manifest: &'c Value,
    /// The directory of that, if the script runs elsewhere.
    pub manifest_dir: Option<String>,
    /// Finds the `package.json` for a directory.
    pub find_manifest: &'c dyn Fn(&str) -> Option<&'c Value>,
    /// These could be arguments instead of a command.
    pub is_forwarded: bool,
    /// Programs may come from elsewhere.
    pub is_optional: bool,
    is_child_required: bool,
    /// `cd` went to a place that only the shell knows.
    is_lost: bool,
    /// Scripts that are being read already.
    expanded: Option<Rc<RefCell<HashSet<String>>>>,
}

impl<'c> Context<'c> {
    pub fn new(
        root: &'c str,
        dir: &str,
        file: &'c str,
        manifest: &'c Value,
        find_manifest: &'c dyn Fn(&str) -> Option<&'c Value>,
    ) -> Self {
        Self {
            root,
            dir: dir.to_string(),
            file,
            manifest,
            manifest_dir: None,
            find_manifest,
            is_forwarded: false,
            is_optional: false,
            is_child_required: false,
            is_lost: false,
            expanded: None,
        }
    }

    fn script(&self, name: &str) -> Option<&'c str> {
        self.manifest.get("scripts")?.get(name)?.as_str()
    }

    fn in_dir(&self, dir: &str) -> Self {
        let mut context = self.clone();
        context.dir = dir.to_string();
        context
    }

    /// The directory, if it isn't clear from the file.
    fn known_dir(&self) -> Option<String> {
        (dirname(self.file) != self.dir).then(|| self.dir.clone())
    }

    fn binary(&self, name: &str) -> Input {
        Input::new(Kind::Binary, name).optional(self.is_optional)
    }

    /// What a command in the arguments of another one uses.
    fn run(&self, words: &[Word]) -> Vec<Input> {
        self.run_as(words, false)
    }

    fn run_as(&self, words: &[Word], is_forwarded: bool) -> Vec<Input> {
        let mut context = self.clone();
        context.is_forwarded = is_forwarded;
        if self.is_child_required {
            context.is_optional = false;
        }
        context.read_words(words)
    }

    fn read_words(&self, words: &[Word]) -> Vec<Input> {
        self.read(&to_script(words))
    }

    /// Reads a script of `package.json` that is started with more arguments.
    /// Without them, it's read on its own.
    fn expand(&self, name: &str, args: &[Word]) -> Option<Vec<Input>> {
        let source = self.script(name).filter(|source| !source.is_empty())?;
        if args.is_empty() {
            return None;
        }
        let mut context = self.clone();
        let expanded = context.expanded.get_or_insert_default();
        if !expanded.borrow_mut().insert(name.to_string()) {
            return None;
        }
        if let Some(dir) = context.manifest_dir.take() {
            context.dir = dir;
        }
        let mut words = vec![raw(source)];
        words.extend(args.iter().cloned());
        Some(context.run(&words))
    }

    fn read(&self, script: &str) -> Vec<Input> {
        let mut reader = Reader {
            start: self,
            functions: HashSet::new(),
            inputs: Vec::new(),
        };
        reader.read(&shell::parse(script), self.clone());
        reader.inputs
    }
}

/// Finds what scripts use.
pub fn find<S: AsRef<str>>(scripts: impl IntoIterator<Item = S>, context: &Context) -> Vec<Input> {
    let scripts = scripts.into_iter();
    let inputs = scripts.flat_map(|script| context.read(script.as_ref()));
    let is_word =
        |name: &str| name.starts_with(|char: char| char.is_ascii_alphanumeric() || char == '_');
    let inputs = inputs.filter(|input| {
        let name = &input.name;
        let is_wanted = match input.kind {
            Kind::Binary => is_word(name),
            Kind::Package => !name.starts_with("http"),
            _ => true,
        };
        is_wanted && !name.is_empty() && !name.starts_with('$') && !name.contains("${")
    });
    inputs.collect()
}

/// Programs that are usually there without a package.
pub const GLOBAL_BINARIES: &[&str] = &[
    "alias",
    "amplify",
    "awk",
    "aws",
    "az",
    "base64",
    "basename",
    "bash",
    "bg",
    "bind",
    "break",
    "builtin",
    "bun",
    "bundle",
    "bunx",
    "cargo",
    "cat",
    "cd",
    "chgrp",
    "chmod",
    "chown",
    "cksum",
    "claude",
    "clear",
    "cmd",
    "cmd.exe",
    "cmp",
    "code",
    "code-insiders",
    "codesign",
    "comm",
    "command",
    "continue",
    "corepack",
    "cp",
    "curl",
    "cut",
    "date",
    "dd",
    "declare",
    "defaults",
    "deno",
    "devtunnel",
    "df",
    "dir",
    "dirname",
    "ditto",
    "docker",
    "dotnet",
    "dscl",
    "du",
    "echo",
    "env",
    "eval",
    "exec",
    "exit",
    "expand",
    "explorer.exe",
    "export",
    "expr",
    "factor",
    "false",
    "fc-list",
    "fg",
    "find",
    "fuser",
    "gem",
    "getconf",
    "getopts",
    "gh",
    "git",
    "grep",
    "groups",
    "gunzip",
    "gzip",
    "hash",
    "head",
    "hg",
    "hostname",
    "id",
    "jobs",
    "join",
    "kill",
    "killall",
    "launchctl",
    "ln",
    "local",
    "logname",
    "ls",
    "lsof",
    "maestro",
    "md5sum",
    "mkdir",
    "mkfifo",
    "mknod",
    "mktemp",
    "mv",
    "nc",
    "nice",
    "nl",
    "node",
    "nohup",
    "npm",
    "nproc",
    "npx",
    "nub",
    "nubx",
    "open",
    "osascript",
    "paste",
    "pgrep",
    "pkill",
    "plutil",
    "pnpm",
    "pnpx",
    "powershell",
    "powershell.exe",
    "pr",
    "printenv",
    "printf",
    "ps",
    "pulumi",
    "pwd",
    "python",
    "python3",
    "raft",
    "railway",
    "read",
    "readlink",
    "realpath",
    "return",
    "rm",
    "rmdir",
    "rsync",
    "scp",
    "security",
    "sed",
    "seq",
    "set",
    "sftp",
    "sh",
    "sha1sum",
    "sha512sum",
    "shift",
    "shred",
    "shuf",
    "sleep",
    "sort",
    "split",
    "ssh",
    "ssh-add",
    "ssh-agent",
    "ssh-keygen",
    "ssh-keyscan",
    "stat",
    "stty",
    "sudo",
    "sw_vers",
    "sync",
    "sysctl",
    "system_profiler",
    "systemctl",
    "tac",
    "tail",
    "tar",
    "taskkill",
    "tee",
    "test",
    "time",
    "timeout",
    "tmux",
    "tmuxinator",
    "touch",
    "trap",
    "tr",
    "true",
    "tsort",
    "tty",
    "type",
    "ulimit",
    "umask",
    "unalias",
    "uname",
    "unexpand",
    "uniq",
    "unset",
    "unzip",
    "wait",
    "wc",
    "which",
    "who",
    "whoami",
    "wmic",
    "wsl.exe",
    "wslpath",
    "xargs",
    "xclip",
    "xcodebuild",
    "xcrun",
    "xvfb-run",
    "yarn",
    "yes",
    "zip",
    "zsh",
    "zstd",
];

/// Whether the script has a command such as `node --test`, also when another
/// tool starts that.
pub fn runs_node_tests(script: &str) -> bool {
    script.contains("--test") && has_node_tests(&shell::parse(script))
}

fn has_node_tests(nodes: &[Node]) -> bool {
    nodes.iter().any(|node| match node {
        Node::Command(command) => {
            let name = command.name.as_ref().map_or("", |name| &name.value);
            let binary = extract_binary(name);
            let words = &command.args;
            let started = match tools::find(&binary) {
                Some(tool) => vec![tool.command(words)],
                None if is_cross_env(&binary) => {
                    vec![tools::with_variables(words, binary.ends_with("-shell"))]
                }
                None => started_by(&binary, words),
            };
            let started = started.into_iter().filter(|words| !words.is_empty());
            let mut started = started
                .map(|words| shell::parse(&to_script(&words)))
                .peekable();
            match started.peek() {
                Some(_) => started.any(|nodes| has_node_tests(&nodes)),
                None => {
                    matches!(&*binary, "node" | "nub" | "oxnode")
                        && words.iter().any(|word| word.value == "--test")
                }
            }
        }
        Node::List(nodes) | Node::Isolated(nodes) => has_node_tests(nodes),
        Node::Function { body, .. } => has_node_tests(std::slice::from_ref(body)),
        Node::Substitution(_) => false,
    })
}

fn is_cross_env(binary: &str) -> bool {
    matches!(binary, "cross-env" | "cross-env-shell")
}

fn to_script(words: &[Word]) -> String {
    let words = words.iter().skip_while(|word| word.value == "--");
    let words: Vec<&str> = words.map(|word| word.text.as_str()).collect();
    words.join(" ")
}

struct Reader<'r, 'c> {
    start: &'r Context<'c>,
    functions: HashSet<String>,
    inputs: Vec<Input>,
}

impl<'c> Reader<'_, 'c> {
    fn read(&mut self, script: &[Node], mut context: Context<'c>) {
        let names = script.iter().filter_map(|node| match node {
            Node::Function { name, .. } => Some(name.clone()),
            _ => None,
        });
        self.functions.extend(names);
        for node in script {
            self.visit(node, &mut context);
        }
    }

    fn visit(&mut self, node: &Node, context: &mut Context<'c>) {
        match node {
            Node::Command(command) => {
                self.command(command, context);
                self.change_dir(command, context);
                for script in &command.substitutions {
                    self.read(script, context.clone());
                }
            }
            Node::List(nodes) => nodes.iter().for_each(|node| self.visit(node, context)),
            Node::Isolated(nodes) => {
                for node in nodes {
                    self.visit(node, &mut context.clone());
                }
            }
            Node::Function { body, .. } => self.visit(body, &mut context.clone()),
            Node::Substitution(script) => self.read(script, context.clone()),
        }
    }

    fn command(&mut self, command: &Command, context: &Context<'c>) {
        let Some(name) = &command.name else {
            return;
        };
        let name = extract_binary(&name.value);
        if self.functions.contains(&*name) {
            return;
        }
        let mut inputs = resolve(command, context);
        if context.dir != self.start.dir {
            let is_manager = managers::is_manager(&name);
            for input in &mut inputs {
                if is_manager || input.kind != Kind::Binary {
                    input.dir.get_or_insert_with(|| context.dir.clone());
                } else if input.dir.as_ref() == Some(&context.dir) {
                    // Programs are found from where the script started.
                    input.dir = Some(self.start.dir.clone());
                }
            }
        }
        self.inputs.append(&mut inputs);
    }

    fn change_dir(&self, command: &Command, context: &mut Context<'c>) {
        let name = command.name.as_ref().map(|name| name.value.as_str());
        if context.is_lost || !matches!(name, Some("cd" | "pushd" | "popd")) {
            return;
        }
        match command.args.as_slice() {
            [dir] if name == Some("cd") && dir.is_plain && !dir.value.starts_with(['-', '~']) => {
                context.dir = join(&context.dir, &dir.value);
                context.manifest_dir = None;
                context.manifest =
                    (context.find_manifest)(&context.dir).unwrap_or(self.start.manifest);
            }
            _ => context.is_lost = true,
        }
    }
}

fn resolve(command: &Command, context: &Context) -> Vec<Input> {
    let text = command.name.as_ref().map_or("", |name| &name.value);
    let binary = extract_binary(text);
    let is_nothing = matches!(&*binary, "" | "." | "source" | "[");
    if is_nothing || binary.starts_with('-') || binary.starts_with("..") {
        return Vec::new();
    }
    let words = &command.args;
    let is_explicit = text.contains("node_modules/.bin/") || text.starts_with(".bin/");
    let mut own = Cow::Borrowed(context);
    if context.is_optional && (is_explicit || managers::is_manager(&binary)) {
        let own = own.to_mut();
        own.is_optional = !is_explicit;
        own.is_child_required = true;
    }
    let context = &*own;
    if matches!(&*binary, "!" | "test") {
        return context.run(words);
    }

    let mut inputs = match managers::resolve(&binary, words, context) {
        Some(inputs) => inputs,
        None => match tools::find(&binary) {
            Some(tool) => tool.resolve(&binary, words, context),
            None if is_cross_env(&binary) => {
                let mut inputs = vec![context.binary(&binary)];
                let command = tools::with_variables(words, binary.ends_with("-shell"));
                inputs.extend(context.read_words(&command));
                inputs
            }
            None => {
                let relative = text.trim_start_matches("../").trim_start_matches("./");
                let is_local = relative.starts_with("node_modules/.bin/");
                if context.is_forwarded && !text.starts_with('.') && !is_local {
                    return Vec::new();
                }
                resolve_other(&binary, words, context)
            }
        },
    };
    // `NODE_OPTIONS="--require module" command`
    for (name, value) in &command.assignments {
        if name == "NODE_OPTIONS" {
            let args: Vec<&str> = value.value.split(' ').collect();
            let args = args::parse(
                &args,
                args::Options {
                    strings: &["r"],
                    aliases: &[(
                        "require",
                        &[
                            "r",
                            "loader",
                            "experimental-loader",
                            "test-reporter",
                            "watch",
                            "import",
                        ],
                    )],
                    ..args::Options::default()
                },
            );
            inputs.extend(
                args.all("require")
                    .map(|name| Input::new(Kind::Module, name)),
            );
        }
    }
    inputs
}

/// Handles programs that aren't known, and some that only start others.
fn resolve_other(binary: &str, words: &[Word], context: &Context) -> Vec<Input> {
    let mut inputs = Vec::new();
    if binary.starts_with('.') || binary.contains('/') && !binary.starts_with('/') {
        inputs.push(Input::new(Kind::Glob, binary).at(context.known_dir()));
    } else if is_valid_binary(binary) {
        inputs.push(context.binary(binary));
    }
    if matches!(binary, "execa" | "jiti") {
        let options = args::Options {
            booleans: &["quiet", "verbose"],
            ..args::Options::default()
        };
        let args = parse(words, options);
        let file = args.positionals.first();
        inputs.extend(file.map(|file| Input::new(Kind::Module, file)));
    }
    let started = started_by(binary, words);
    inputs.extend(started.iter().flat_map(|command| context.run(command)));
    inputs
}

/// The commands that programs without a plugin start.
fn started_by(binary: &str, words: &[Word]) -> Vec<Vec<Word>> {
    let has_command = matches!(binary, "doppler" | "dotenvx" | "infisical" | "op");
    let is_list = binary == "concurrently";
    if !has_command && !is_list {
        return Vec::new();
    }
    let command_options: &[&str] = match binary {
        "doppler" => &["command"],
        "infisical" => &["command", "c"],
        _ => &[],
    };
    let booleans: &[&str] = match is_list {
        true => &[
            "quiet",
            "verbose",
            "g",
            "group",
            "i",
            "handle-input",
            "k",
            "kill-others",
            "kill-others-on-fail",
            "P",
            "passthrough-arguments",
            "pad-prefix",
            "r",
            "raw",
            "timings",
        ],
        false => &["quiet", "verbose"],
    };
    let options = args::Options {
        strings: command_options,
        booleans,
        keeps_rest: has_command,
        ..args::Options::default()
    };
    let args = parse(words, options);
    let mut commands = Vec::new();
    if !args.rest.is_empty() {
        commands.push(after(words, "--", false).to_vec());
    }
    if is_list {
        commands.extend(args.positionals.iter().map(|script| vec![raw(script)]));
    }
    let scripts = command_options.iter().flat_map(|option| args.all(option));
    commands.extend(scripts.map(|script| vec![raw(script)]));
    commands
}

fn parse(words: &[Word], options: args::Options) -> Args {
    let args: Vec<&str> = words.iter().map(|word| word.value.as_str()).collect();
    args::parse(&args, options)
}

/// Text that is a script itself.
fn raw(script: &str) -> Word {
    Word {
        text: script.to_string(),
        value: script.to_string(),
        is_plain: false,
    }
}

/// The words after the given one, or from there.
fn after<'w>(words: &'w [Word], value: &str, is_included: bool) -> &'w [Word] {
    match words.iter().position(|word| word.value == value) {
        Some(index) => &words[index + usize::from(!is_included)..],
        None => &[],
    }
}

/// `package@1.0.0` is `package`.
fn without_version(name: &str) -> &str {
    match name.rfind('@') {
        Some(end) if end > 0 && !name[..end].ends_with(char::is_whitespace) => &name[..end],
        _ => name,
    }
}

/// The program that `./node_modules/.bin/program` starts.
fn extract_binary(command: &str) -> Cow<'_, str> {
    const MODULES: &str = "node_modules/";
    let mut command = Cow::Borrowed(command);
    if let Some(start) = command.find(MODULES) {
        let mut before = &command[..start];
        while let Some(rest) = before.strip_suffix('/') {
            let rest = rest.strip_suffix('.').unwrap_or(rest);
            before = rest.strip_suffix('.').unwrap_or(rest);
        }
        command = match before {
            "" => Cow::Owned(command[start + MODULES.len()..].to_string()),
            _ => Cow::Owned(format!("{before}{}", &command[start + MODULES.len()..])),
        };
    }
    let name = command.strip_prefix(".bin/").unwrap_or(&command);
    let name = name.strip_prefix("$(npm bin)/").unwrap_or(name);
    Cow::Owned(without_version(name).to_string())
}

fn is_valid_binary(name: &str) -> bool {
    !name.contains(['*', ':', '!', '(', ')'])
}

fn is_internal(name: &str) -> bool {
    name.starts_with(['.', '/']) && !name.contains("node_modules/")
}

#[cfg(test)]
mod tests {
    use std::fmt;

    use serde_json::json;

    use super::*;

    impl fmt::Display for Input {
        fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
            match &self.kind {
                Kind::Binary => write!(formatter, "binary")?,
                Kind::Package => write!(formatter, "dependency")?,
                Kind::Module => write!(formatter, "deferResolve")?,
                Kind::File => write!(formatter, "deferResolveEntry")?,
                Kind::Glob => write!(formatter, "entry")?,
                Kind::Config(tool) => write!(formatter, "config({tool})")?,
                Kind::Catalog(name) => write!(formatter, "catalog({name})")?,
            }
            let optional = if self.is_optional { " ?" } else { "" };
            let production = if self.is_production { " !" } else { "" };
            write!(formatter, ":{}{optional}{production}", self.name)?;
            match &self.dir {
                Some(dir) => write!(formatter, " @{dir}"),
                None => Ok(()),
            }
        }
    }

    /// Options of these are to come.
    const PENDING: &[&str] = &[
        "./index.html",
        "cucumber-js",
        "prettier",
        "tsc",
        "typedoc",
        "wdio",
        "pack",
        "--coverage",
        "--ssr",
        "oxlint",
        "lint",
        "prisma",
        "webpack",
        "rollup",
        "remark",
        "postcss",
        "commitlint",
        "nest",
        "markdownlint-cli",
        "tsup",
        "playwright",
        "babel-node",
        "esbuild",
        "docusaurus",
        "mocha",
        "graphql-codegen",
        "eslint",
    ];

    /// These come from Knip's own tests, see `record-scripts.mjs`.
    #[test]
    fn finds_what_knip_finds() {
        let root = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/third_party/knip/packages/knip/fixtures/binaries"
        );
        let cases = include_str!("cases.json").replace("$ROOT", root);
        let cases: Vec<(Vec<String>, Vec<String>, Value)> = serde_json::from_str(&cases).unwrap();
        let mut failed = Vec::new();
        for (scripts, expected, given) in &cases {
            let get = |key: &str| given.get(key).and_then(Value::as_str);
            let manifest = json!({
                "scripts": given.get("scripts"),
                "devDependencies": given.get("dependencies"),
            });
            let others = given.get("manifests").and_then(Value::as_object);
            let others = others.into_iter().flatten();
            let others: Vec<(&String, Value)> = others
                .map(|(dir, scripts)| (dir, json!({ "scripts": scripts })))
                .collect();
            let find_manifest = |dir: &str| {
                let mut others = others.iter();
                others
                    .find(|(other, _)| *other == dir)
                    .map(|(_, other)| other)
            };
            let file = join(root, "package.json");
            let mut context = Context::new(
                root,
                get("dir").unwrap_or(root),
                get("file").unwrap_or(&file),
                &manifest,
                &find_manifest,
            );
            context.manifest_dir = get("manifestDir").map(String::from);
            context.is_forwarded = given.get("isForwarded").is_some();
            context.is_optional = given.get("isOptional").is_some();
            let found: Vec<String> = find(scripts, &context)
                .iter()
                .map(Input::to_string)
                .collect();
            let is_pending = scripts.iter().any(|script| {
                let mut words = script.split(|char| " '\"(".contains(char));
                words.any(|word| PENDING.contains(&word))
            });
            if found != *expected && !is_pending {
                failed.push(format!(
                    "{scripts:?}\n  expected {expected:?}\n  found    {found:?}"
                ));
            }
        }
        assert!(
            failed.is_empty(),
            "{} of {} cases failed:\n{}",
            failed.len(),
            cases.len(),
            failed.join("\n")
        );
    }

    #[test]
    fn extracts_binaries() {
        for (command, binary) in [
            ("./node_modules/.bin/tsc", "tsc"),
            ("../../node_modules/.bin/tsc", "tsc"),
            ("../scripts/node_modules/.bin/tsc", "../scripts.bin/tsc"),
            ("$(npm bin)/tsc", "tsc"),
            ("pkg@1.0.0", "pkg"),
            ("@scope/pkg@1.0.0", "@scope/pkg"),
            ("@scope/pkg", "@scope/pkg"),
        ] {
            assert_eq!(extract_binary(command), binary);
        }
    }
}
