//! Vite, Vitest and tools that have their settings in the configuration of Vite.
//! See https://vite.dev/config/ and https://vitest.dev/config/.

use std::collections::BTreeMap;

use oxc_ast::ast::Program;
use serde_json::Value;

use super::{
    ast::options_of, babel, bundlers::find_built, is_internal, linters::find_in_oxlint, names,
    table::find, texts, ConfigFile, FromCode, Input, Project,
};
use crate::{
    project::{
        commands,
        config::EXTENSIONS,
        inputs::Kind,
        path::{dirname, join},
    },
    value::strings,
};

pub const CONFIG: &str = "vite.config.{js,mjs,ts,cjs,mts,cts}";
pub const MOCKS: &str = "**/__mocks__/**/*.?(c|m)[jt]s?(x)";
pub const TESTS: &str = "**/*.{bench,benchmark,test,test-d,spec,spec-d}.?(c|m)[jt]s?(x)";
const BENCHMARKS: &str = "**/*.{bench,benchmark}.?(c|m)[jt]s?(x)";
const TYPE_TESTS: &str = "**/*.{test,spec}-d.?(c|m)[jt]s?(x)";

pub fn vite(config: &Value, file: &ConfigFile) -> Vec<Input> {
    resolve(config, file, false)
}

pub fn vite_code(program: &Program, file: &ConfigFile) -> FromCode {
    FromCode {
        inputs: find_in_plugins(program, file),
        is_complete: false,
    }
}

/// The module for Nuxt has its settings there.
pub fn pwa_in_nuxt(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let options = config.get("pwa").into_iter();
    options
        .filter_map(|options| service_worker(options, file))
        .collect()
}

/// Its configuration has one of Vite for each part of the program.
pub fn electron(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let dir = file.project.dir;
    let mut inputs = Vec::new();
    let defaults = find("electron-vite").production.iter();
    for (name, default) in ["main", "preload", "renderer"].iter().zip(defaults) {
        let Some(section) = config.get(name) else {
            continue;
        };
        let entries = find_entries(section);
        if entries.is_empty() {
            inputs.push(Input::entry(join(dir, default)).production());
        }
        let page = entries.iter().find(|path| path.ends_with(".html"));
        let page = join(dir, page.unwrap_or(default));
        if *name == "renderer" {
            inputs.push(root_alias(dirname(&page), None));
        }
        let entries = entries.into_iter();
        inputs.extend(entries.map(|path| Input::new(Kind::File, join(dir, path)).production()));
    }
    inputs
}

/// Plugins that find files by themselves, with the option for the directories.
const FINDERS: &[(&[&str], &str, &str, &str)] = &[
    (
        &["vite-plugin-pages"],
        "dirs",
        "src/pages",
        "**/*.{vue,jsx,tsx,md,mdx}",
    ),
    (
        &[
            "vite-plugin-vue-layouts",
            "vite-plugin-vue-layouts-next",
            "vite-plugin-vue-meta-layouts",
        ],
        "layoutsDirs",
        "src/layouts",
        "**/*.vue",
    ),
];

/// The options for files of a program with Solid, and where they are by default.
pub const SOLID: &[(&str, &str)] = &[
    ("entryServer", "src/entry-server.{tsx,jsx,ts,js,mjs}"),
    ("entryClient", "src/entry-client.{tsx,jsx,ts,js,mjs}"),
    ("app", "src/{App,app}.{tsx,jsx,ts,js}"),
    ("document", "src/Document.{tsx,jsx}"),
    ("env", "env.{ts,js}"),
];

/// See https://github.com/solidjs/solid-vite-plugin.
pub fn solid(program: &Program, file: &ConfigFile) -> Vec<Input> {
    let config = file.read(file.path).unwrap_or_default();
    let root = join(file.project.dir, text(&config, "/root").unwrap_or("."));
    let mut inputs = Vec::new();
    let named = |path: &str| Input::new(Kind::File, path).production().within(&root);
    for options in options_of(program, file, &["@solidjs/vite-plugin"]) {
        inputs.extend(text(&options, "/serverFunctions/configure").map(named));
        let start = options
            .get("start")
            .filter(|start| **start != Value::Bool(false));
        let Some(start) = start else {
            continue;
        };
        let has_own = |key: &str, default: &str| {
            let files = || file.project.glob(&root, &[default.to_string()]);
            start.get(key).is_some_and(Value::is_string) || !files().is_empty()
        };
        let [server, client] = [SOLID[0], SOLID[1]].map(|(key, default)| has_own(key, default));
        // The others are for generating the ones that aren't there.
        let skipped: &[&str] = match options.get("ssr") {
            None | Some(Value::Bool(false)) if client => &["entryServer", "setup", "app"],
            None | Some(Value::Bool(false)) => &["entryServer", "setup"],
            Some(Value::Bool(true)) if server && client => &["app", "document"],
            _ => &[],
        };
        for name in ["middleware", "instrument", "setup"] {
            let path = start.get(name).and_then(Value::as_str);
            inputs.extend(path.filter(|_| !skipped.contains(&name)).map(named));
        }
        let files = SOLID.iter().filter(|(name, _)| !skipped.contains(name));
        inputs.extend(files.filter_map(|(name, default)| match start.get(name) {
            Some(Value::String(path)) => Some(named(path)),
            Some(Value::Bool(false)) if *name == "env" => None,
            _ => Some(Input::entry(*default).production().within(&root)),
        }));
    }
    inputs
}

/// See https://github.com/solidjs/filesystem-routing.
pub fn filesystem_routing(program: &Program, file: &ConfigFile) -> Vec<Input> {
    let config = file.read(file.path).unwrap_or_default();
    let root = join(file.project.dir, text(&config, "/root").unwrap_or("."));
    let mut calls = options_of(program, file, &["filesystem-routing/vite"]);
    if calls.is_empty() {
        calls.push(Value::Null);
    }
    let mut inputs = Vec::new();
    for options in calls {
        let dir = options.get("dir").and_then(Value::as_str);
        let own = options.get("extensions").and_then(Value::as_array);
        let mut extensions = strings(options.get("extensions"));
        // The defaults can be a part of the list.
        if own.is_none_or(|own| own.len() > extensions.len()) {
            extensions.extend(["js", "jsx", "ts", "tsx", "tsrx"]);
        }
        let dir = join(&root, dir.unwrap_or("src/routes"));
        let patterns = extensions.iter().map(|name| format!("**/*.{name}"));
        inputs.extend(patterns.map(|pattern| Input::entry(pattern).production().within(&dir)));
    }
    inputs
}

/// What is used without settings.
pub fn find_defaults(project: &Project) -> Vec<Input> {
    let mut inputs = Vec::new();
    let production = |path: &str| Input::entry(path).production();
    if project.glob(project.dir, &[CONFIG.to_string()]).is_empty() {
        inputs = page(project.dir, Some("public"));
    }
    for (names, _, dir, files) in FINDERS {
        if names.iter().any(|name| project.is_listed(name)) {
            inputs.push(production(&join(dir, files)));
        }
    }
    if project.is_listed("vite-plugin-pages") {
        let names = ["~pages", "~react-pages", "~solid-pages"];
        inputs.extend(names.map(|name| Input::new(Kind::Ignore("ignoreUnresolved"), name)));
    }
    inputs
}

pub fn vitest(config: &Value, file: &ConfigFile) -> Vec<Input> {
    resolve(config, file, true)
}

/// The page that Vite starts with, and what `/` means in it.
fn page(root: &str, public: Option<&str>) -> Vec<Input> {
    let index = Input::new(Kind::File, "index.html").production();
    vec![index.within(root), root_alias(root, public)]
}

pub fn root_alias(root: &str, public: Option<&str>) -> Input {
    let public = public.map(|dir| join(dir, "*"));
    let targets = public.into_iter().chain(["./*".to_string()]).collect();
    Input::new(Kind::Alias(targets), "/*").within(root)
}

/// The worker that Workbox adds the list of files to.
fn service_worker(options: &Value, file: &ConfigFile) -> Option<Input> {
    let get = |path: &str, default| text(options, path).unwrap_or(default).to_string();
    let is_own = text(options, "/strategies") == Some("injectManifest");
    let path = join(&get("/srcDir", "public"), &get("/filename", "sw.js"));
    is_own.then(|| Input::new(Kind::File, join(file.dir(), &path)).production())
}

/// What plugins of Vite use.
fn find_in_plugins(program: &Program, file: &ConfigFile) -> Vec<Input> {
    let wrappers = [
        "@rolldown/plugin-babel",
        "@vitejs/plugin-react",
        "vite-plugin-babel",
    ];
    let mut inputs = Vec::new();
    for options in options_of(program, file, &wrappers) {
        let nested = ["babel", "babelConfig"].map(|key| options.get(key));
        for config in [Some(&options)].into_iter().chain(nested).flatten() {
            inputs.extend(babel::find_dependencies(config, true));
        }
    }
    for options in options_of(program, file, &["@mdx-js/rollup"]) {
        let provider = options.get("providerImportSource").and_then(Value::as_str);
        let provider = provider.filter(|name| !is_internal(name));
        inputs.extend(provider.map(|name| Input::module(name).within(file.dir()).production()));
    }
    for (names, key, _, files) in FINDERS {
        for options in options_of(program, file, names) {
            let dirs = texts(options.get(key)).into_iter();
            let files = dirs.map(|dir| join(file.dir(), &join(dir, files)));
            inputs.extend(files.map(|path| Input::entry(path).production()));
        }
    }
    let workers = options_of(program, file, &["vite-plugin-pwa"]);
    inputs.extend(
        workers
            .iter()
            .filter_map(|options| service_worker(options, file)),
    );

    let in_dir = |path: &str| Input::new(Kind::File, join(file.dir(), path)).production();
    for options in options_of(program, file, &["laravel-vite-plugin"]) {
        let own = Some(&options).filter(|options| !options.is_object());
        let lists = [own, options.get("input"), options.get("ssr")];
        inputs.extend(lists.into_iter().flat_map(texts).map(in_dir));
    }
    inputs
}

fn text<'c>(config: &'c Value, path: &str) -> Option<&'c str> {
    config.pointer(path).and_then(Value::as_str)
}

fn resolve(config: &Value, file: &ConfigFile, is_vitest: bool) -> Vec<Input> {
    let cwd = file.project.dir;
    let mut inputs = vec![Input::entry(join(cwd, "src/vite-env.d.ts"))];
    let mut patterns = Vec::new();
    // `vitest.workspace.ts` has a list, with patterns for projects in it.
    let configs = match config {
        Value::Array(configs) => {
            patterns.extend(strings(Some(config)));
            configs.iter().filter(|config| config.is_object()).collect()
        }
        config => vec![config],
    };
    for config in configs {
        let root = resolve_one(config, file, is_vitest, None, &mut inputs);
        if file.project.is_listed("vite-plus") {
            inputs.extend(find_in_vite_plus(config, file));
        }
        let projects = config.pointer("/test/projects").and_then(Value::as_array);
        for project in projects.into_iter().flatten() {
            if let Some(pattern) = project.as_str() {
                patterns.push(pattern);
                continue;
            }
            inputs.extend(text(project, "/extends").map(|path| Input::config("vitest", path)));
            resolve_one(project, file, is_vitest, Some(&root), &mut inputs);
        }
    }
    inputs.extend(find_projects(&patterns, file));
    inputs
}

/// It has settings for tsdown, Oxlint, lint-staged and tasks too.
fn find_in_vite_plus(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let mut inputs = config.get("pack").map_or(Vec::new(), find_built);
    let lint = config.get("lint").filter(|_| file.project.uses("oxlint"));
    inputs.extend(lint.into_iter().flat_map(|lint| find_in_oxlint(lint, file)));
    let tasks = config.pointer("/run/tasks").and_then(Value::as_object);
    let tasks = tasks.into_iter().flat_map(|tasks| tasks.values());
    let tasks = tasks.map(|task| task.get("command").unwrap_or(task));
    let staged = config.get("staged").and_then(Value::as_object);
    let staged = staged.into_iter().flat_map(|commands| commands.values());
    let commands = tasks
        .chain(staged)
        .flat_map(|commands| strings(Some(commands)));
    inputs.extend(file.commands(commands).into_iter().map(|mut input| {
        input.is_optional |= input.kind == Kind::Binary;
        input
    }));
    inputs
}

/// Projects are configuration files, or directories with one.
fn find_projects(patterns: &[&str], file: &ConfigFile) -> Vec<Input> {
    let find = |patterns: Vec<String>| file.project.glob(file.project.dir, &patterns);
    let mut files = find(patterns.iter().map(ToString::to_string).collect());
    files.retain(|path| is_config(path));
    let in_dirs = patterns.iter().flat_map(|pattern| {
        let extensions = "{ts,mts,cts,js,mjs,cjs}";
        match pattern.strip_prefix('!') {
            Some(pattern) => vec![format!("!{}", join(pattern, "**"))],
            None => ["vitest", "vite"]
                .map(|name| join(pattern, &format!("{name}.config.{extensions}")))
                .to_vec(),
        }
    });
    let mut by_dir: BTreeMap<String, String> = BTreeMap::new();
    for path in find(in_dirs.collect()) {
        // The one of Vitest counts more, and is the last by name.
        let own = by_dir.entry(dirname(&path).to_string()).or_default();
        *own = path.max(std::mem::take(own));
    }
    files.extend(by_dir.into_values());
    let files = files.into_iter();
    files.map(|path| Input::config("vitest", path)).collect()
}

/// Whether it's a name such as `vitest.unit.config.ts`.
fn is_config(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let mut parts = name.split('.');
    matches!(parts.next(), Some("vite" | "vitest"))
        && (parts.next() == Some("config") || parts.next() == Some("config"))
}

/// Adds what a configuration or a project in it uses. Gives the root of its tests,
/// which projects have too.
fn resolve_one(
    config: &Value,
    file: &ConfigFile,
    is_vitest: bool,
    inherited: Option<&str>,
    inputs: &mut Vec<Input>,
) -> String {
    let cwd = file.project.dir;
    let test = config.get("test").filter(|test| test.is_object());
    let own_root = text(config, "/root");
    let vite_root = join(cwd, own_root.unwrap_or("."));
    // Tests of a project with its own file are next to that.
    let base = if file.is_nested { file.dir() } else { cwd };
    let test_root = match text(config, "/test/root") {
        Some(root) => join(cwd, root),
        None => match inherited.filter(|_| own_root.is_none()) {
            Some(root) => root.to_string(),
            None if file.is_nested => base.to_string(),
            None => vite_root.clone(),
        },
    };

    let public = match config.get("publicDir") {
        Some(Value::Bool(false)) => None,
        dir => Some(dir.and_then(Value::as_str).unwrap_or("public")),
    };
    inputs.extend(page(&vite_root, public));
    if test.is_some() || is_vitest {
        let test = test.unwrap_or(&Value::Null);
        find_tests(test, &test_root, base, file, inputs);
        inputs.extend(find_dependencies(test, &test_root));
        inputs.extend(find_aliases(test.get("alias"), cwd));
        let pages = find_test_pages(test);
        if !pages.is_empty() && !file.project.is_production && test_root != vite_root {
            inputs.push(root_alias(&test_root, public));
        }
        let pages = pages.into_iter();
        inputs.extend(pages.map(|path| Input::new(Kind::File, path).within(&test_root)));
    }
    inputs.extend(find_aliases(config.pointer("/resolve/alias"), cwd));
    let extensions = strings(config.pointer("/resolve/extensions")).into_iter();
    let extensions = extensions.filter(|name| name.starts_with('.') && !EXTENSIONS.contains(name));
    inputs.extend(extensions.map(|name| Input::entry(format!("src/**/*{name}"))));
    let external = strings(config.pointer("/ssr/external")).into_iter();
    inputs.extend(external.map(|name| Input::package(name).optional(true)));

    let environments = config.get("environments").and_then(Value::as_object);
    let environments = environments.into_iter().flat_map(|map| map.values());
    for config in [config].into_iter().chain(environments) {
        let list = |path: &str| strings(config.pointer(path));
        // `a > b` is about `b` as `a` has it.
        let optimized = list("/optimizeDeps/include").into_iter();
        let optimized = optimized.map(|name| name.split('>').next().unwrap_or(name).trim());
        let named = [list("/resolve/dedupe"), list("/resolve/external")].concat();
        let named = named.into_iter().chain(optimized);
        inputs.extend(named.map(|name| Input::package(name).optional(true)));

        let mut entries = texts(config.get("input"));
        entries.extend(find_entries(config));
        entries.extend(text(config, "/build/ssr"));
        let entries = entries.into_iter();
        inputs.extend(entries.map(|path| to_page_or_module(path, &vite_root)));
    }
    test_root
}

/// What Vite builds.
fn find_entries(config: &Value) -> Vec<&str> {
    let options = ["/build/rolldownOptions", "/build/rollupOptions"];
    let options = options.iter().find_map(|path| config.pointer(path));
    let mut entries = texts(options.and_then(|options| options.get("input")));
    entries.extend(texts(config.pointer("/build/lib/entry")));
    entries
}

fn to_page_or_module(path: &str, root: &str) -> Input {
    Input::new(Kind::File, join(root, path)).production()
}

fn find_tests(test: &Value, root: &str, base: &str, file: &ConfigFile, inputs: &mut Vec<Input>) {
    let dir = text(test, "/dir").map(|dir| {
        join(
            if test.get("root").is_some() {
                root
            } else {
                base
            },
            dir,
        )
    });
    let dir = dir.as_deref().unwrap_or(root);
    let has_entry = file.project.has_entry("vitest");
    let list = |path: &str| test.pointer(path).filter(|list| list.is_array());
    let included = list("/include");
    let mut add = |included: Option<&Value>, defaults: &str| {
        let patterns = match included {
            Some(patterns) => strings(Some(patterns)),
            None => vec![defaults],
        };
        let patterns = patterns
            .into_iter()
            .filter(|pattern| !pattern.starts_with('!'));
        inputs.extend(patterns.map(|pattern| Input::entry(join(dir, pattern))));
    };
    if included.is_some() || !has_entry {
        add(included, TESTS);
    }
    for (path, defaults) in [
        ("/benchmark/include", BENCHMARKS),
        ("/typecheck/include", TYPE_TESTS),
    ] {
        if list(path).is_some() || included.is_some() {
            add(list(path), defaults);
        }
    }
    if !has_entry {
        inputs.push(Input::entry(join(root, MOCKS)));
    }
}

/// The pages that run tests in a browser.
fn find_test_pages(test: &Value) -> Vec<&str> {
    let browser = test.get("browser").filter(|browser| browser.is_object());
    let is_disabled = |browser: &&Value| browser.get("enabled") == Some(&Value::Bool(false));
    let Some(browser) = browser.filter(|browser| !is_disabled(browser)) else {
        return Vec::new();
    };
    let own = text(browser, "/testerHtmlPath");
    let instances = browser.get("instances").and_then(Value::as_array);
    match instances.filter(|instances| !instances.is_empty()) {
        Some(instances) => {
            let pages = instances.iter();
            pages
                .filter_map(|instance| text(instance, "/testerHtmlPath").or(own))
                .collect()
        }
        None => own.into_iter().collect(),
    }
}

fn find_dependencies(test: &Value, root: &str) -> Vec<Input> {
    let in_root = |name: &str| Input::module(name).within(root);
    let mut inputs = Vec::new();
    inputs.extend(text(test, "/environment").and_then(|name| environment(name, None)));
    let reporters = test.get("reporters");
    let reporters = reporters
        .and_then(Value::as_str)
        .into_iter()
        .chain(names(reporters));
    inputs.extend(reporters.filter_map(|name| reporter(name, root)));
    let coverage = test.get("coverage").filter(|coverage| coverage.is_object());
    if let Some(coverage) = coverage {
        let is_enabled = coverage.get("enabled") != Some(&Value::Bool(false));
        match coverage.get("provider") {
            Some(Value::String(provider)) => {
                let custom = text(coverage, "/customProviderModule");
                inputs.extend(coverage_provider(provider, custom, root));
            }
            None if is_enabled => inputs.extend(coverage_provider("v8", None, root)),
            _ => {}
        }
    }
    let modules = [
        "setupFiles",
        "globalSetup",
        "snapshotSerializers",
        "snapshotEnvironment",
        "runner",
        "diff",
    ];
    for key in modules {
        inputs.extend(strings(test.get(key)).into_iter().map(in_root));
    }
    inputs.extend(text(test, "/typecheck/checker").map(|name| checker(name, root)));
    let workspace = test.get("workspace").and_then(Value::as_array);
    for project in workspace.into_iter().flatten() {
        inputs.extend(
            project
                .get("test")
                .into_iter()
                .flat_map(|test| find_dependencies(test, root)),
        );
    }
    inputs
}

/// The package with an environment for tests. `root` is for paths in arguments.
pub fn environment(name: &str, root: Option<&str>) -> Option<Input> {
    let package = match name {
        "node" => return None,
        _ if is_internal(name) => {
            return Some(Input::module(name).at(root.map(String::from)));
        }
        "jsdom" | "happy-dom" => name.to_string(),
        "edge-runtime" => "@edge-runtime/vm".to_string(),
        name => format!("vitest-environment-{name}"),
    };
    Some(Input::package(package).optional(name == "nuxt"))
}

pub fn reporter(name: &str, root: &str) -> Option<Input> {
    const BUILT_IN: &[&str] = &[
        "agent",
        "basic",
        "blob",
        "default",
        "dot",
        "github-actions",
        "hanging-process",
        "html",
        "json",
        "junit",
        "minimal",
        "tap",
        "tap-flat",
        "tree",
        "verbose",
    ];
    match name {
        _ if BUILT_IN.contains(&name) => None,
        _ if is_internal(name) => Some(Input::module(name).within(root)),
        _ => Some(Input::package(name)),
    }
}

pub fn coverage_provider(name: &str, custom: Option<&str>, root: &str) -> Option<Input> {
    match name {
        "v8" | "istanbul" | "c8" => Some(Input::package(format!("@vitest/coverage-{name}"))),
        _ => custom.map(|path| Input::module(path).within(root)),
    }
}

/// The program that checks types.
pub fn checker(name: &str, root: &str) -> Input {
    match name {
        "tsc" => Input::package("typescript"),
        "vue-tsc" => Input::package(name),
        _ if name.contains("node_modules/.bin/") => {
            Input::new(Kind::Binary, commands::extract_binary(name))
        }
        _ if name.starts_with(['.', '/']) => Input::module(name).within(root),
        _ => Input::new(Kind::Binary, name),
    }
}

/// Handles `{ find: replacement }` and lists of those.
pub fn find_aliases(aliases: Option<&Value>, dir: &str) -> Vec<Input> {
    let pairs: Vec<(&str, Vec<&str>)> = match aliases {
        Some(Value::Object(map)) => {
            let pairs = map.iter();
            pairs
                .map(|(name, value)| (name.as_str(), strings(Some(value))))
                .collect()
        }
        Some(Value::Array(items)) => {
            let pairs = items
                .iter()
                .filter_map(|item| Some((text(item, "/find")?, strings(item.get("replacement")))));
            pairs.collect()
        }
        _ => Vec::new(),
    };
    let pairs = pairs.into_iter().filter(|(_, targets)| !targets.is_empty());
    pairs
        .flat_map(|(name, targets)| aliases_of(name, &targets, dir))
        .collect()
}

/// What an alias stands for, by itself and at the start of a path. It can be a
/// package too.
pub fn aliases_of(name: &str, targets: &[&str], dir: &str) -> Vec<Input> {
    let with_star = |path: &str| match path.ends_with('*') {
        true => path.to_string(),
        false => format!("{}/*", path.trim_end_matches('/')),
    };
    let alias =
        |name: &str, targets: Vec<String>| Input::new(Kind::Alias(targets), name).within(dir);
    let mut inputs = Vec::new();
    // webpack has a mark for names that are only an alias by themselves.
    let exact = name.strip_suffix('$');
    let name = exact.unwrap_or(name);
    if name.len() > 1 {
        inputs.push(alias(
            name,
            targets.iter().map(ToString::to_string).collect(),
        ));
    }
    if exact.is_none() {
        let starred = targets.iter().map(|target| with_star(target)).collect();
        inputs.push(alias(&with_star(name), starred));
    }
    let packages = targets
        .iter()
        .filter(|target| !target.starts_with(['.', '/']));
    inputs.extend(packages.map(|name| Input::package(*name).optional(true)));
    inputs
}
