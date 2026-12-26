//! Tools that run tests, besides Jest and Vitest, and tools that show components.

use std::path::Path;

use oxc_ast::ast::Program;
use serde_json::Value;

use super::{
    ast::{exported, method_options, values_of},
    babel, is_internal, names, one_or_more,
    table::find,
    vite, ConfigFile, FromCode, Input, Project,
};
use crate::{
    project::{
        glob::Globs,
        inputs::Kind,
        path::{dirname, extension, is_in_node_modules, join, relative, to_text},
        shell::Word,
    },
    value::{parse_yaml_documents, strings},
};

fn text<'c>(config: &'c Value, path: &str) -> Option<&'c str> {
    config.pointer(path).and_then(Value::as_str)
}

fn entries<'p>(patterns: impl IntoIterator<Item = &'p str>) -> Vec<Input> {
    patterns.into_iter().map(Input::entry).collect()
}

pub fn in_dir(dir: &str, pattern: &str) -> Input {
    Input::entry(match pattern.strip_prefix('!') {
        Some(pattern) => format!("!{}", join(dir, pattern)),
        None => join(dir, pattern),
    })
}

pub const MOCHA_REPORTERS: &[&str] = &[
    "base",
    "dot",
    "doc",
    "tap",
    "json",
    "html",
    "list",
    "min",
    "spec",
    "nyan",
    "xunit",
    "markdown",
    "progress",
    "landing",
    "json-stream",
    "jsonstream",
];
const GITHUB: &[&str] = &["github-actions", "githubactions"];

/// The module of a reporter that isn't a part of Mocha.
pub fn mocha_reporter(name: &str) -> Option<Input> {
    let lowercase = name.to_lowercase();
    let is_built_in = [MOCHA_REPORTERS, GITHUB].concat().contains(&&*lowercase);
    (!is_built_in).then(|| Input::module(name))
}

/// The pattern for tests in a directory.
pub fn mocha_files<'e>(extensions: impl IntoIterator<Item = &'e str>) -> String {
    let extensions = extensions.into_iter().flat_map(|names| names.split(','));
    let extensions = extensions.map(|name| name.trim_start_matches('.'));
    let extensions: Vec<&str> = extensions.collect();
    match extensions[..] {
        [] => "*.{js,cjs,mjs}".to_string(),
        [extension] => format!("*.{extension}"),
        _ => format!("*.{{{}}}", extensions.join(",")),
    }
}

pub fn mocha(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let dir = file.project.dir;
    let list = |key| strings(config.get(key));
    let is_recursive = config.get("recursive") == Some(&Value::Bool(true));
    let below = if is_recursive { "**/" } else { "" };
    let files = format!("{below}{}", mocha_files(list("extension")));

    let specs = list("spec").into_iter().map(|path| {
        let is_dir = Path::new(&join(dir, path)).is_dir();
        if is_dir {
            join(path, &files)
        } else {
            path.to_string()
        }
    });
    let mut specs: Vec<String> = specs.collect();
    if specs.is_empty() {
        specs.push(format!("**/test/{files}"));
    }
    let ignored = ["ignore", "exclude"].into_iter().flat_map(list);
    specs.extend(ignored.map(|pattern| format!("!{pattern}")));
    let mut inputs: Vec<Input> = specs.into_iter().map(Input::entry).collect();
    let in_file = list("file").into_iter();
    inputs.extend(in_file.map(|path| Input::new(Kind::File, path).within(dir)));

    let mut modules = list("require");
    let options = list("node-option").into_iter().filter_map(|option| {
        let (name, value) = option.split_once('=')?;
        let names = ["import", "require", "loader", "experimental-loader"];
        names.contains(&name).then_some(value)
    });
    modules.extend(options);
    if config.get("node-option").is_none() {
        modules.extend(["import", "loader"].into_iter().flat_map(list));
    }
    let modules = modules.into_iter().map(Input::module);
    let reporter = text(config, "/reporter").and_then(mocha_reporter);
    inputs.extend(modules.chain(reporter).map(|input| input.within(dir)));
    inputs
}

pub fn ava(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let mut inputs = match config.get("files") {
        Some(files) => entries(strings(Some(files))),
        None => entries(find("ava").entry.iter().copied()),
    };
    let mut command = vec!["node".to_string()];
    let arguments = strings(config.get("nodeArguments")).into_iter();
    command.extend(arguments.map(String::from));
    let required = names(config.get("require")).into_iter();
    command.extend(required.map(|name| format!("--require {name}")));
    inputs.extend(run_in(file, &command.join(" "), file.project.dir));
    if config.get("typescript").is_some() {
        inputs.push(Input::package("@ava/typescript"));
    }
    inputs
}

/// What a command in a configuration file uses. The program can be a global one.
fn run_in(file: &ConfigFile, command: &str, dir: &str) -> Vec<Input> {
    let inputs = file.project.commands_in(dir, [command], file.path);
    let inputs = inputs.into_iter().map(|mut input| {
        input.is_optional |= input.kind == Kind::Binary;
        input.dir.get_or_insert_with(|| dir.to_string());
        input
    });
    inputs.collect()
}

pub const CT_PAGE: &str = "playwright/index.{js,ts,jsx,tsx}";

pub fn playwright_ct(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let mut inputs = find_in_playwright(config, file);
    inputs.push(Input::entry(CT_PAGE));
    inputs
}

pub fn find_in_playwright(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let projects = config.get("projects").and_then(Value::as_array);
    let projects = projects.map_or(std::slice::from_ref(config), Vec::as_slice);
    let mut inputs = Vec::new();
    for project in projects {
        let dir = text(project, "/testDir").or_else(|| text(config, "/testDir"));
        let test_dir = join(file.dir(), dir.unwrap_or("."));
        let mut matched = [project, config].into_iter();
        let matched = matched.find_map(|config| config.get("testMatch"));
        let patterns = match (strings(matched), matched) {
            // A regular expression, which can be about any file.
            (patterns, Some(_)) if patterns.is_empty() && dir.is_some() => {
                vec!["**/*.?(c|m)[jt]s?(x)"]
            }
            (patterns, _) if patterns.is_empty() => find("playwright").entry.to_vec(),
            (patterns, _) => patterns,
        };
        for pattern in patterns {
            let name = pattern.strip_prefix("**/").unwrap_or(pattern);
            inputs.push(Input::entry(join(&test_dir, &join("**", name))));
            // Patterns are for the whole path, such as `e2e/a.spec.ts`.
            let mut above = dirname(&test_dir);
            while above.len() > 1 {
                let path = join(above, name);
                if relative(&test_dir, &path).is_some() {
                    inputs.push(Input::entry(path));
                }
                above = dirname(above);
            }
        }
    }
    for key in ["globalSetup", "globalTeardown"] {
        let paths = strings(config.get(key)).into_iter();
        inputs.extend(paths.map(|path| Input::new(Kind::File, join(file.dir(), path))));
    }
    let servers = projects.iter().chain([config]);
    let servers = servers.filter_map(|config| config.get("webServer"));
    for server in servers.flat_map(one_or_more) {
        if let Some(command) = text(server, "/command") {
            let dir = join(file.dir(), text(server, "/cwd").unwrap_or("."));
            inputs.extend(run_in(file, command, &dir));
        }
    }
    const BUILT_IN: &[&str] = &[
        "dot", "line", "list", "junit", "html", "blob", "json", "github", "null", "failures",
        "perfetto", "coverage",
    ];
    let reporter = config.get("reporter");
    let reporters = reporter.and_then(Value::as_str).into_iter();
    let reporters = reporters.chain(names(reporter));
    let reporters = reporters.filter(|name| !BUILT_IN.contains(name));
    // Another file can give the path to a package that is only for that file.
    let reporters = reporters.map(|name| {
        Input::module(name).optional(crate::path::is_absolute(name) && is_in_node_modules(name))
    });
    inputs.extend(reporters);
    inputs
}

pub const CYPRESS_TESTS: &str = "cypress/e2e/**/*.cy.{js,jsx,ts,tsx}";
pub const CYPRESS_E2E: &str = "cypress/support/e2e.{js,jsx,ts,tsx}";
pub const CYPRESS_COMPONENT: &str = "cypress/support/component.{js,jsx,ts,tsx}";

pub fn cypress(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let kinds = [
        ("e2e", CYPRESS_TESTS, CYPRESS_E2E),
        ("component", "**/*.cy.{js,jsx,ts,tsx}", CYPRESS_COMPONENT),
    ];
    let mut inputs = Vec::new();
    let mut support = Vec::new();
    for (name, tests, own_support) in kinds {
        let config = config.get(name);
        let get = |key| config.and_then(|config| config.get(key));
        match get("specPattern") {
            Some(patterns) => inputs.extend(entries(strings(Some(patterns)))),
            None if name == "e2e" || config.is_some() => inputs.push(Input::entry(tests)),
            None => {}
        }
        support.extend(strings(get("supportFile")));
        if config.is_some() && get("supportFile").is_none() {
            inputs.push(Input::entry(own_support));
        }
    }
    if support.is_empty() {
        inputs.extend(entries(find("cypress").entry[1..].iter().copied()));
    }
    let support = support.into_iter();
    inputs.extend(support.map(|path| Input::new(Kind::File, path).within(file.project.dir)));

    let configs = [Some(config), config.get("e2e"), config.get("component")];
    for config in configs.into_iter().flatten() {
        let Some(reporter) = text(config, "/reporter") else {
            continue;
        };
        let is_own = matches!(reporter, "junit" | "teamcity") || is_in_mocha_7(reporter);
        inputs.extend((!is_own).then(|| Input::module(reporter)));
        let options = text(config, "/reporterOptions/configFile");
        let options = options.filter(|_| reporter == "cypress-multi-reporters");
        let options = options.and_then(|path| file.read(&join(file.dir(), path)));
        let enabled = options
            .iter()
            .filter_map(|options| text(options, "/reporterEnabled"));
        let enabled = enabled.flat_map(|names| names.split(',')).map(str::trim);
        let enabled = enabled.filter(|name| !is_in_mocha_7(name));
        inputs.extend(enabled.map(Input::module));
    }
    inputs
}

/// Cypress comes with it.
fn is_in_mocha_7(reporter: &str) -> bool {
    MOCHA_REPORTERS.contains(&&*reporter.to_lowercase())
}

pub fn jasmine(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let dir = text(config, "/spec_dir").unwrap_or(".");
    let mut inputs = Vec::new();
    match config.get("spec_files") {
        Some(files) => {
            let files = strings(Some(files)).into_iter();
            inputs.extend(files.map(|pattern| in_dir(dir, pattern)));
        }
        None => inputs.push(Input::entry(find("jasmine").entry[0])),
    }
    let helpers = strings(config.get("helpers")).into_iter();
    inputs.extend(helpers.map(|pattern| in_dir(dir, pattern)));
    let modules = ["requires", "loader"].into_iter();
    let modules = modules.flat_map(|key| strings(config.get(key)));
    inputs.extend(modules.map(|name| Input::module(name).within(file.project.dir)));
    inputs
}

pub fn karma(program: &Program, file: &ConfigFile) -> Vec<Input> {
    let configs = method_options(program, file, "set");
    configs
        .iter()
        .flat_map(|config| find_in_karma(config, file))
        .collect()
}

fn find_in_karma(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let frameworks = strings(config.get("frameworks")).into_iter();
    let frameworks = frameworks.map(|name| match name {
        "jasmine" => Input::package("jasmine-core"),
        // Many are a part of their plugin.
        name => Input::package(name).optional(true),
    });
    let mut inputs: Vec<Input> = frameworks.collect();
    match config.get("plugins") {
        Some(plugins) => {
            let plugins = strings(Some(plugins)).into_iter();
            inputs.extend(plugins.map(|name| match is_internal(name) {
                true => Input::module(name),
                false => Input::package(name),
            }));
        }
        None => {
            let names = file.project.listed("devDependencies").into_iter();
            let names = names.filter(|name| name.starts_with("karma-"));
            inputs.extend(names.map(Input::package));
        }
    }
    let base = join(file.dir(), text(config, "/basePath").unwrap_or("."));
    let files = config.get("files").map_or(&[][..], one_or_more).iter();
    let files = files.filter_map(|item| item.as_str().or_else(|| text(item, "/pattern")));
    inputs.extend(files.map(|pattern| in_dir(&base, pattern)));
    let excluded = strings(config.get("exclude")).into_iter();
    inputs.extend(excluded.map(|pattern| in_dir(&base, &format!("!{pattern}"))));
    inputs
}

pub fn cucumber(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let is_data = matches!(extension(file.path), ".json" | ".yaml" | ".yml");
    let has_default = config.get("default").is_some();
    let profiles = config.as_object().filter(|_| is_data || has_default);
    let mut configs: Vec<&Value> = match profiles {
        Some(profiles) => profiles.values().collect(),
        None => vec![config],
    };
    if is_data && !has_default {
        configs.push(&Value::Null);
    }
    let configs = configs.into_iter();
    configs
        .flat_map(|config| find_in_cucumber(config, file))
        .collect()
}

fn find_in_cucumber(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let dir = file.project.dir;
    let support = |path: &str, files: &str| {
        let is_dir = Path::new(&join(dir, path)).is_dir();
        Input::entry(if is_dir {
            join(path, files)
        } else {
            path.to_string()
        })
    };
    let list = |key| strings(config.get(key)).into_iter();
    let mut inputs: Vec<Input> = match config.get("import") {
        Some(_) => list("import")
            .map(|path| support(path, "**/*.@(js|cjs|mjs)"))
            .collect(),
        None => entries(find("cucumber").entry.iter().copied()),
    };
    inputs.extend(list("require").map(|path| support(path, "**/*.js")));
    inputs.extend(list("requireModule").map(Input::module));
    inputs.extend(list("loader").map(|name| Input::module(name).within(dir)));
    const BUILT_IN: &[&str] = &[
        "html",
        "json",
        "junit",
        "message",
        "pretty",
        "progress",
        "progress-bar",
        "rerun",
        "snippets",
        "summary",
        "usage",
        "usage-json",
    ];
    // `name:file`, or `"name":"file"`.
    let formats = names(config.get("format"))
        .into_iter()
        .filter_map(|format| match format.strip_prefix('"') {
            Some(format) => format.split('"').next(),
            None => format.split(':').next(),
        });
    let formats = formats.filter(|name| !BUILT_IN.contains(name));
    inputs.extend(formats.map(Input::module));
    inputs
}

pub fn web_test_runner(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let groups = config.get("groups").map_or(&[][..], one_or_more);
    let files = [config].into_iter().chain(groups);
    let files = files.flat_map(|config| strings(config.get("files")));
    files
        .map(|pattern| in_dir(file.project.dir, pattern))
        .collect()
}

pub fn webdriver_io(program: &Program, file: &ConfigFile) -> Vec<Input> {
    let config = exported(program, file, "config");
    config.map_or(Vec::new(), |config| find_in_webdriver(&config, file))
}

fn find_in_webdriver(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let suites = config.get("suites").and_then(Value::as_object);
    let suites = suites.into_iter().flat_map(|suites| suites.values());
    let specs = config.get("specs").into_iter().chain(suites);
    let specs = specs
        .flat_map(one_or_more)
        .flat_map(|specs| strings(Some(specs)));
    let mut inputs: Vec<Input> = specs.map(|path| in_dir(file.dir(), path)).collect();
    let runner = text(config, "/runner").or_else(|| text(config, "/runner/0"));
    let kinds = [
        ("framework", strings(config.get("framework"))),
        ("runner", vec![runner.unwrap_or("local")]),
        ("reporter", names(config.get("reporters"))),
        ("service", names(config.get("services"))),
    ];
    for (kind, names) in kinds {
        let names = names.into_iter();
        let names = names.filter(|name| !name.starts_with("file://") && !is_internal(name));
        inputs.extend(names.map(|name| {
            if name.starts_with('@') {
                return Input::package(name);
            }
            let name = name.to_lowercase();
            let community = format!("wdio-{name}-{kind}");
            Input::package(match file.project.is_listed(&community) {
                true => community,
                false => format!("@wdio/{name}-{kind}"),
            })
        }));
    }
    inputs
}

pub fn tsd(config: &Value, _: &ConfigFile) -> Vec<Input> {
    let mut inputs = entries(strings(config.get("testFiles")));
    let dir = text(config, "/directory");
    inputs.extend(dir.map(|dir| Input::entry(join(dir, "**/*.test-d.{ts,tsx}"))));
    inputs
}

pub fn nyc(config: &Value, _: &ConfigFile) -> Vec<Input> {
    let modules = ["extends", "require"].into_iter();
    let modules = modules.flat_map(|key| strings(config.get(key)));
    modules.map(Input::module).collect()
}

pub const BORP_TESTS: &str = "**/*.test.{js,mjs,cjs,ts,mts,cts}";

/// The module of `./a.js:out.txt`.
pub fn borp_reporter(name: &str) -> Option<Input> {
    let name = name.split(':').next().unwrap_or(name);
    let is_built_in = ["spec", "tap", "dot", "junit", "lcov", "gh"].contains(&name);
    (!is_built_in).then(|| Input::module(name))
}

pub fn borp(config: &Value, _: &ConfigFile) -> Vec<Input> {
    let mut inputs = match config.get("files") {
        Some(files) => entries(strings(Some(files))),
        None => vec![Input::entry(BORP_TESTS)],
    };
    let reporters = strings(config.get("reporters")).into_iter();
    inputs.extend(reporters.filter_map(borp_reporter));
    inputs
}

pub const EVALS: &str = "**/*.eval.?(m)ts";

pub fn evalite(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let has_entry = file.project.has_entry("evalite");
    let tests = (!has_entry).then(|| Input::entry(EVALS));
    let modules = strings(config.get("setupFiles")).into_iter();
    modules.map(Input::module).chain(tests).collect()
}

pub fn stryker(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let runner = text(config, "/testRunner").filter(|name| *name != "command");
    let runner = runner.map(|name| format!("@stryker-mutator/{name}-runner"));
    let checkers = strings(config.get("checkers")).into_iter();
    let checkers = checkers.map(|name| format!("@stryker-mutator/{name}-checker"));
    let mut inputs: Vec<Input> = runner
        .into_iter()
        .chain(checkers)
        .map(Input::package)
        .collect();
    let plugins = strings(config.get("plugins")).into_iter();
    inputs.extend(
        plugins
            .filter(|name| !name.contains('*'))
            .map(Input::module),
    );
    let vitest = text(config, "/vitest/configFile");
    inputs.extend(vitest.map(|path| Input::config("vitest", path).within(file.project.dir)));
    inputs
}

pub const STORIES: &str = "**/*.@(mdx|stories.@(mdx|js|jsx|mjs|ts|tsx))";
const PREVIEW: &str = "{manager,preview}.{js,jsx,ts,tsx,mjs,mts,cjs,cts}";

pub fn storybook_code(program: &Program, file: &ConfigFile) -> FromCode {
    let options = values_of(program, file, "babel");
    let found = options
        .iter()
        .flat_map(|options| babel::find_dependencies(options, true));
    FromCode {
        inputs: found.collect(),
        is_complete: false,
    }
}

pub fn find_in_storybook(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let mut inputs = Vec::new();
    if !file.project.has_entry("storybook") {
        inputs.extend(entries(find("storybook").entry[..2].iter().copied()));
        inputs.push(Input::entry(join(file.dir(), PREVIEW)));
    }
    let stories = config.get("stories").map_or(&[][..], one_or_more).iter();
    let stories = stories.filter_map(|item| match item {
        Value::String(pattern) => Some(join(file.dir(), pattern)),
        _ => {
            let dir = join(file.dir(), text(item, "/directory")?);
            Some(join(&dir, text(item, "/files").unwrap_or(STORIES)))
        }
    });
    let stories: Vec<String> = stories.collect();
    match stories.is_empty() {
        true => inputs.push(Input::entry(STORIES)),
        false => inputs.extend(stories.into_iter().map(Input::entry)),
    }

    // Many things are a name, or an object with one.
    let name_of = |value: &'_ Value| -> Option<String> {
        let name = value.as_str().or_else(|| text(value, "/name"))?;
        Some(name.to_string())
    };
    let addons = config.get("addons").map_or(&[][..], one_or_more).iter();
    let addons: Vec<String> = addons.filter_map(name_of).collect();
    if addons.iter().any(|name| name == "@storybook/addon-vitest") {
        let providers = ["@vitest/coverage-v8", "@vitest/coverage-istanbul"];
        inputs.extend(providers.map(|name| Input::package(name).optional(true)));
    }
    inputs.extend(addons.into_iter().map(Input::module));
    let builder = config.pointer("/core/builder");
    match builder.and_then(name_of) {
        Some(name) if name.starts_with("webpack") => {
            let parts = ["builder", "manager"].into_iter();
            inputs.extend(parts.map(|part| Input::package(format!("@storybook/{part}-{name}"))));
        }
        name => inputs.extend(name.map(Input::module)),
    }
    let framework = config.get("framework").and_then(name_of);
    inputs.extend(framework.map(Input::module));
    let paths = ["/framework/options/builder", "/core/builder/options"].into_iter();
    let path = paths.filter_map(|path| config.pointer(path)?.get("viteConfigPath")?.as_str());
    let dir = file.project.dir;
    inputs.extend(path.map(|path| Input::config("vite", path).within(dir)));
    inputs
}

pub const LADLE_STORIES: &str = "src/**/*.stories.{js,jsx,ts,tsx,mdx}";
pub const LADLE_PROVIDER: &str = ".ladle/components.{js,jsx,ts,tsx}";

pub fn ladle(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let stories = match config.get("stories") {
        Some(stories) => strings(Some(stories)),
        None => vec![LADLE_STORIES],
    };
    let mut inputs = entries([LADLE_PROVIDER].into_iter().chain(stories));
    let vite = text(config, "/viteConfig");
    inputs.extend(vite.map(|path| Input::config("vite", path).within(file.project.dir)));
    inputs
}

pub fn react_cosmos(config: &Value, _: &ConfigFile) -> Vec<Input> {
    let dir = text(config, "/fixturesDir");
    let suffix = text(config, "/fixtureFileSuffix").unwrap_or("fixture");
    let ending = "{js,jsx,ts,tsx,md,mdx}";
    let base = dir.unwrap_or(".");
    let mut inputs = vec![
        in_dir(dir.unwrap_or("__fixtures__"), &format!("**/*.{ending}")),
        in_dir(base, &format!("**/*.{suffix}.{ending}")),
        in_dir(base, &format!("**/{suffix}.{ending}")),
        Input::entry("**/cosmos.decorator.{jsx,tsx}"),
    ];
    let plugins = strings(config.get("plugins")).into_iter();
    inputs.extend(plugins.map(Input::module));
    inputs
}

pub fn msw(config: &Value, _: &ConfigFile) -> Vec<Input> {
    let dirs = strings(config.get("workerDirectory")).into_iter();
    dirs.map(|dir| in_dir(dir, "mockServiceWorker.js"))
        .collect()
}

pub fn nodemon(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let maps = ["execMap", "events"].into_iter();
    let maps = maps.filter_map(|key| config.get(key)?.as_object());
    let commands = maps.flat_map(|commands| commands.values());
    let commands = config.get("exec").into_iter().chain(commands);
    let commands = commands.filter_map(Value::as_str);
    commands
        .flat_map(|command| run_in(file, command, file.project.dir))
        .collect()
}

pub fn tsx_defaults(project: &Project) -> Vec<Input> {
    {
        let is_test = |binary: &str, words: &[Word]| {
            binary == "tsx" && words.iter().any(|word| word.value == "--test")
        };
        let patterns = super::node::TESTS.iter().copied();
        entries(patterns.filter(|_| project.runs(&is_test)))
    }
}

pub const RSTEST_TESTS: &str = "**/*.{test,spec}.?(c|m)[jt]s?(x)";
pub const RSTEST_MOCKS: &str = "**/__mocks__/**/*.?(c|m)[jt]s?(x)";

pub fn rstest(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let base = if file.is_nested {
        file.dir()
    } else {
        file.project.dir
    };
    let root = join(base, text(config, "/root").unwrap_or("."));
    let mut inputs = Vec::new();
    match config.get("projects").and_then(Value::as_array) {
        Some(projects) => {
            let mut seen = vec![file.path.to_string()];
            find_rstest_projects(projects, &root, &root, file, &mut seen, &mut inputs);
        }
        None => inputs.extend(find_in_rstest(config, &root, &root, file)),
    }
    if !file.is_nested {
        let provider = text(config, "/coverage/provider").unwrap_or("istanbul");
        let coverage = format!("@rstest/coverage-{provider}");
        inputs.push(Input::package(coverage).optional(true));
    }
    inputs
}

/// Finds the projects in `dir`. Their roots and aliases are relative to `top`,
/// where the tests start.
fn find_rstest_projects(
    projects: &[Value],
    dir: &str,
    top: &str,
    file: &ConfigFile,
    seen: &mut Vec<String>,
    inputs: &mut Vec<Input>,
) {
    let project = file.project;
    let mut patterns = Vec::new();
    for own in projects {
        if let Some(pattern) = own.as_str() {
            patterns.push(pattern.replace("<rootDir>/", ""));
            continue;
        }
        let root = text(own, "/root").map(|root| join(top, &root.replace("<rootDir>", dir)));
        inputs.extend(find_in_rstest(
            own,
            root.as_deref().unwrap_or(dir),
            top,
            file,
        ));
    }
    let with = |end: &str| {
        patterns
            .iter()
            .map(|path| join(path, end))
            .collect::<Vec<_>>()
    };
    let configs = with("rstest.config.{js,cjs,mjs,ts,cts,mts}");
    let mut files = project.glob(dir, &[&patterns[..], &configs].concat());
    files.retain(|path| path.contains("rstest"));
    // A directory doesn't need a configuration.
    let is_project = Globs::new(&patterns);
    let mut dirs: Vec<String> = Vec::new();
    for path in project.glob(dir, &with("**")) {
        let above = Path::new(&path).ancestors().skip(1).map(to_text);
        for own in above.take_while(|own| relative(dir, own).is_some_and(|own| !own.is_empty())) {
            let is_wanted = relative(dir, &own).is_some_and(|own| is_project.matches(own));
            let has_config = files.iter().any(|path| dirname(path) == own);
            if is_wanted && !has_config && !dirs.contains(&own) {
                dirs.push(own);
            }
        }
    }
    for own in dirs {
        inputs.extend(find_in_rstest(&Value::Null, &own, top, file));
    }
    let is_same = |dir: &str| {
        let manifest = project.manifest_for(dir);
        manifest.is_some_and(|manifest| std::ptr::eq(manifest, project.manifest))
    };
    for path in files {
        if seen.contains(&path) {
            continue;
        }
        seen.push(path.clone());
        let own_dir = dirname(&path).to_string();
        let own = is_same(&own_dir).then(|| file.read(&path)).flatten();
        let Some(own) = own else {
            inputs.push(Input::config("rstest", path));
            continue;
        };
        inputs.push(Input::new(Kind::File, path));
        match own.get("projects").and_then(Value::as_array) {
            Some(projects) => {
                find_rstest_projects(projects, &own_dir, top, file, seen, inputs);
            }
            None => {
                let root = text(&own, "/root").map(|root| join(top, root));
                let root = root.unwrap_or(own_dir);
                inputs.extend(find_in_rstest(&own, &root, top, file));
            }
        }
    }
}

fn find_in_rstest(config: &Value, root: &str, top: &str, file: &ConfigFile) -> Vec<Input> {
    let mut inputs = Vec::new();
    let to_root = |path: &str| path.replace("<rootDir>", root);
    if !file.project.has_entry("rstest") {
        let mut patterns = match config.get("include") {
            Some(patterns) => strings(Some(patterns)),
            None => vec![RSTEST_TESTS],
        };
        patterns.push(RSTEST_MOCKS);
        let excluded = config.get("exclude");
        let excluded = excluded.map(|own| own.get("patterns").unwrap_or(own));
        let excluded = strings(excluded).into_iter();
        let excluded = excluded.map(|pattern| format!("!{pattern}"));
        let patterns = patterns.into_iter().map(String::from).chain(excluded);
        let patterns: Vec<String> = patterns.map(|pattern| to_root(&pattern)).collect();
        // Other projects can have the files that this one excludes.
        match patterns.iter().any(|pattern| pattern.starts_with('!')) {
            true => {
                let files = file.project.glob(root, &patterns).into_iter();
                inputs.extend(files.map(|path| Input::new(Kind::File, path)));
            }
            false => inputs.extend(patterns.iter().map(|pattern| in_dir(root, pattern))),
        }
    }
    let environment = config.get("testEnvironment");
    let environment = environment.and_then(|own| own.as_str().or_else(|| text(own, "/name")));
    let environment = environment.filter(|name| *name != "node");
    inputs.extend(environment.map(Input::package));
    let modules = ["setupFiles", "globalSetup"].into_iter();
    let modules = modules.flat_map(|key| strings(config.get(key)));
    inputs.extend(modules.map(|path| Input::module(to_root(path)).within(root)));
    if config.pointer("/browser/enabled") == Some(&Value::Bool(true)) {
        inputs.extend(["@rstest/browser", "playwright"].map(Input::package));
    }
    inputs.extend(vite::find_aliases(config.pointer("/resolve/alias"), top));
    inputs
}

/// See https://docs.maestro.dev/api-reference/commands. A flow has its settings
/// first, and then its commands.
pub fn maestro(file: &ConfigFile) -> Vec<Input> {
    let [settings, commands] = &parse_yaml_documents(&file.source())[..] else {
        return Vec::new();
    };
    let mut inputs = Vec::new();
    for key in ["onFlowStart", "onFlowComplete"] {
        find_in_flow(settings.get(key), &mut inputs);
    }
    find_in_flow(Some(commands), &mut inputs);
    let inputs = inputs.into_iter();
    let inputs = inputs.filter(|input| !input.name.contains("${"));
    inputs.map(|input| input.within(file.dir())).collect()
}

fn find_in_flow(commands: Option<&Value>, inputs: &mut Vec<Input>) {
    let commands = commands.and_then(Value::as_array);
    for command in commands.into_iter().flatten() {
        let path = |key: &str| {
            let value = command.get(key)?;
            value.as_str().or_else(|| value.get("file")?.as_str())
        };
        inputs.extend(path("runScript").map(|path| Input::new(Kind::File, path)));
        for key in ["runFlow", "retry"] {
            inputs.extend(path(key).map(|path| Input::config("maestro", path)));
        }
        for key in ["runFlow", "repeat", "retry"] {
            let nested = command.get(key).and_then(|value| value.get("commands"));
            find_in_flow(nested, inputs);
        }
    }
}
