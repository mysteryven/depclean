//! Services and tools for deploying.

use std::{borrow::Cow, collections::HashSet, path::Path};

use oxc_ast::ast::*;
use oxc_ast_visit::{walk, Visit};
use oxc_span::SourceType;
use serde_json::Value;

use super::{
    ast, file, is_internal, items, module_or_package, text, values, ConfigFile, FromProgram, Input,
    Plugin, Project,
};
use crate::{
    package::resolve_module,
    path::{dirname, extension, join},
    scan,
    value::{self, strings},
};

fn production(pattern: impl Into<String>) -> Input {
    Input::entry(pattern).production()
}

/// See https://docs.aws.amazon.com/cdk/v2/guide/cli.html#cli-config.
pub const AWS_CDK: Plugin = Plugin {
    name: "aws-cdk",
    enablers: &["aws-cdk", "aws-cdk-lib"],
    config: &["cdk.json"],
    resolve_config: Some(|config, file| {
        let scripts = ["build", "app"].into_iter();
        let scripts = scripts.filter_map(|key| text(config, key));
        let mut inputs = file.optional_commands_in(file.dir(), scripts);
        inputs.extend(strings(config.get("plugin")).into_iter().map(Input::module));
        inputs
    }),
    ..super::PLUGIN
};

/// See https://developers.cloudflare.com/cf/projects/cloudflare-config.
pub const CLOUDFLARE: Plugin = Plugin {
    name: "cloudflare",
    enablers: &["cf"],
    config: &["cloudflare.config.ts"],
    resolve_program: Some(|program, _| {
        let entries = ast::collect_values(program, "entrypoint").into_iter();
        FromProgram::complete(entries.map(|path| file(path).production()).collect())
    }),
    ..super::PLUGIN
};

const FUNCTIONS: &str = "netlify/functions";
const EDGE_FUNCTIONS: &str = "netlify/edge-functions";

/// See https://docs.netlify.com/build/configure-builds/file-based-configuration.
pub const NETLIFY: Plugin = Plugin {
    name: "netlify",
    enablers: &["netlify-cli", "@netlify/*"],
    is_enabled: Some(|project| project.has("netlify.toml")),
    config: &["netlify.toml"],
    production: &[
        "netlify/functions/{*,*/index}.{js,mjs,cjs,ts,tsx,mts,cts}",
        "netlify/edge-functions/{*,*/index}.{js,jsx,mjs,mts,ts,tsx}",
        "netlify/server/index.{js,mjs,ts,mts}",
    ],
    resolve_config: Some(resolve_netlify),
    resolve: Some(|project| {
        let dirs = [FUNCTIONS, EDGE_FUNCTIONS].into_iter();
        dirs.flat_map(|dir| find_named(project, project.dir, dir))
            .collect()
    }),
    ..super::PLUGIN
};

/// The functions with the name of their directory: `a/a.ts`.
fn find_named(project: &Project, base: &str, dir: &str) -> Vec<Input> {
    let pattern = join(dir, "*/*.{js,jsx,mjs,cjs,ts,tsx,mts,cts}");
    let files = project.glob(base, &[pattern]).into_iter();
    let files = files.filter(|path| {
        let (dir, name) = path.rsplit_once('/').unwrap_or_default();
        dir.rsplit('/').next() == name.split('.').next()
    });
    files.map(|path| file(path).production()).collect()
}

fn resolve_netlify(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let null = &Value::Null;
    let build = config.get("build").unwrap_or(null);
    let functions = config.get("functions").unwrap_or(null);
    let local = |path: &str| join("", path.trim_start_matches('/'));
    let base = local(text(build, "base").unwrap_or_default());
    let dir = match file.dir().ends_with(&format!("/{base}")) {
        true => file.dir().to_string(),
        false => join(file.project.root, &base),
    };
    let dir = match base.is_empty() {
        true => file.project.dir,
        false => &dir,
    };

    let functions_dir = text(functions, "directory").or_else(|| text(build, "functions"));
    let functions_dir = local(functions_dir.unwrap_or(FUNCTIONS));
    let edge_dir = local(text(build, "edge_functions").unwrap_or(EDGE_FUNCTIONS));
    let mut patterns = vec![
        format!("{functions_dir}/{{*,*/index}}.{{js,mjs,cjs,ts,tsx,mts,cts}}"),
        format!("{edge_dir}/{{*,*/index}}.{{js,jsx,mjs,mts,ts,tsx}}"),
        "netlify/server/index.{js,mjs,ts,mts}".to_string(),
    ];
    // Options are for all functions, or for some of them.
    let list = |key: &str| {
        let own = [functions].into_iter().chain(values(Some(functions)));
        own.flat_map(|options| strings(options.get(key)))
            .collect::<Vec<_>>()
    };
    let mut included = list("included_files");
    included.extend(strings(config.pointer("/server/includedFiles")));
    let included = included.into_iter().filter(|path| !path.starts_with('!'));
    patterns.extend(included.map(local));
    let mut inputs: Vec<Input> = patterns.into_iter().map(production).collect();
    inputs.extend(
        [functions_dir, edge_dir]
            .iter()
            .flat_map(|name| find_named(file.project, dir, name)),
    );

    let contexts: Vec<&Value> = values(config.get("context")).collect();
    let plugins = [config].into_iter().chain(contexts.iter().copied());
    let plugins = plugins.flat_map(|section| items(section.get("plugins")));
    let plugins = plugins.filter_map(|plugin| text(plugin, "package"));
    inputs.extend(plugins.map(|name| match name.starts_with('/') {
        true => Input::module(format!(".{name}")),
        false => module_or_package(name),
    }));
    let external = list("external_node_modules").into_iter();
    inputs.extend(external.map(|name| Input::package(name).production()));
    let mut inputs: Vec<Input> = inputs.into_iter().map(|input| input.within(dir)).collect();

    let sections = [Some(build), config.get("dev")].into_iter().flatten();
    let commands = sections
        .chain(contexts)
        .filter_map(|section| text(section, "command"));
    inputs.extend(file.optional_commands_in(dir, commands));
    inputs
}

/// See https://pm2.keymetrics.io/docs/usage/application-declaration.
pub const PM2: Plugin = Plugin {
    name: "pm2",
    enablers: &["pm2"],
    config: &["{pm2,ecosystem}.config.{json,js,cjs,mjs}"],
    resolve_config: Some(|config, file| {
        let apps = config.get("apps").unwrap_or(config);
        let apps = apps
            .as_array()
            .map_or(std::slice::from_ref(apps), Vec::as_slice);
        let apps = apps.iter().chain([config]).filter_map(|app| {
            let script = text(app, "script")?;
            // Without a path it's a program.
            let is_path = script.contains('/') || !extension(script).is_empty();
            let dir = text(app, "cwd").filter(|dir| !dir.starts_with('/'));
            let dir = join(file.project.dir, dir.unwrap_or_default());
            is_path.then(|| super::file(script).within(&dir))
        });
        apps.collect()
    }),
    ..super::PLUGIN
};

/// See https://www.serverless.com/framework/docs/providers/aws/guide/serverless.yml.
pub const SERVERLESS: Plugin = Plugin {
    name: "serverless-framework",
    enablers: &["serverless"],
    config: &["serverless.{js,cjs,mjs,ts,cts,mts,yml,yaml}"],
    resolve_config: Some(resolve_serverless),
    ..super::PLUGIN
};

/// See https://github.com/oss-serverless/osls.
pub const OSLS: Plugin = Plugin {
    name: "osls",
    enablers: &["osls"],
    ..SERVERLESS
};

fn resolve_serverless(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let mut inputs = Vec::new();
    let functions = load_variable(config.get("functions"), file.dir());
    let groups = functions
        .as_array()
        .map_or(std::slice::from_ref(&*functions), Vec::as_slice);
    for group in groups {
        let group = load_variable(Some(group), file.dir());
        for function in values(Some(&group)) {
            let function = load_variable(Some(function), file.dir());
            if let Some(handler) = text(&function, "handler") {
                inputs.push(to_handler(handler).within(file.project.dir));
            }
        }
    }
    let plugins = load_variable(config.get("plugins"), file.dir());
    let local = text(&plugins, "localPath").map(|path| join(file.dir(), path));
    let modules = plugins.get("modules").unwrap_or(&plugins);
    for name in names_in(modules) {
        inputs.push(match &local {
            _ if is_internal(name) => super::file(join(file.dir(), name)).production(),
            Some(dir) => super::file(name).within(dir).production(),
            None => Input::package(name),
        });
    }
    for options in ["/custom/esbuild", "/build/esbuild"] {
        let options = config.pointer(options);
        let is_set = |value: &&Value| !matches!(value, Value::Null | Value::Bool(false));
        if let Some(options) = options.filter(is_set) {
            inputs.push(Input::package("esbuild").optional(true));
            let injected = strings(options.get("inject")).into_iter();
            inputs.extend(injected.map(|path| super::file(join(file.dir(), path)).production()));
        }
    }
    inputs
}

fn names_in(list: &Value) -> impl Iterator<Item = &str> {
    items(Some(list)).iter().filter_map(Value::as_str)
}

/// `src/a.handler` is the export `handler` of `src/a`.
fn to_handler(handler: &str) -> Input {
    let path = handler.rsplit_once('.').map_or(handler, |(path, _)| path);
    file(path).production()
}

/// The value in another file, for `${file(a.yml):b.c}`.
fn load_variable<'v>(value: Option<&'v Value>, dir: &str) -> Cow<'v, Value> {
    let value = value.unwrap_or(&Value::Null);
    let variable = value.as_str().and_then(|text| text.strip_prefix("${file("));
    let Some((path, rest)) = variable.and_then(|text| text.split_once(')')) else {
        return Cow::Borrowed(value);
    };
    let path = join(dir, path.trim());
    let source = std::fs::read_to_string(&path).unwrap_or_default();
    let values = value::parse_variants(Path::new(&path), &source, dir);
    let mut content = values.into_iter().next();
    if let Some(key) = rest.strip_prefix(':') {
        let key = key.split([' ', ',', '}']).next().unwrap_or(key);
        let mut keys = key.split('.');
        content = keys.try_fold(content.unwrap_or_default(), |value, key| {
            value.get(key).cloned()
        });
    }
    Cow::Owned(content.unwrap_or_default())
}

/// See https://sst.dev/docs/reference/config.
pub const SST: Plugin = Plugin {
    name: "sst",
    enablers: &["sst"],
    config: &["sst.config.ts"],
    resolve_program: Some(|program, file| {
        let mut finder = Handlers::default();
        finder.visit_program(program);
        // Most of it is in files next to it.
        for source in std::mem::take(&mut finder.imports) {
            let path = resolve_module(Path::new(&join(dirname(file.path), &source)));
            let source = path.and_then(|path| std::fs::read_to_string(path).ok());
            let _ = scan::parse(&source.unwrap_or_default(), SourceType::ts(), |program| {
                finder.visit_program(program);
            });
        }
        let handlers = finder.found.iter().filter(|handler| handler.contains('.'));
        FromProgram::complete(handlers.map(|handler| to_handler(handler)).collect())
    }),
    ..super::PLUGIN
};

/// Finds the functions in `{ handler: 'a.b' }`, `c.route('d', 'a.b')` and
/// `c.subscribe('a.b')`.
#[derive(Default)]
struct Handlers {
    imports: HashSet<String>,
    found: HashSet<String>,
}

impl Handlers {
    fn import(&mut self, source: Option<&str>) {
        let source = source.filter(|source| source.starts_with('.'));
        self.imports.extend(source.map(String::from));
    }
}

impl<'a> Visit<'a> for Handlers {
    fn visit_import_declaration(&mut self, import: &ImportDeclaration<'a>) {
        self.import(import.source.value.as_str());
    }

    fn visit_import_expression(&mut self, import: &ImportExpression<'a>) {
        self.import(ast::string_value(&import.source));
    }

    fn visit_object_expression(&mut self, object: &ObjectExpression<'a>) {
        self.found.extend(ast::property_values(object, "handler"));
        walk::walk_object_expression(self, object);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Expression::StaticMemberExpression(callee) = &call.callee {
            let argument = |index: usize| {
                let argument = call.arguments.get(index)?.as_expression()?;
                ast::string_value(argument).map(String::from)
            };
            self.found.extend(match callee.property.name.as_str() {
                "route" => argument(1),
                "subscribe" => argument(1).or_else(|| argument(0)),
                _ => None,
            });
        }
        walk::walk_call_expression(self, call);
    }
}

/// See https://supabase.com/docs/guides/functions/function-configuration.
pub const SUPABASE: Plugin = Plugin {
    name: "supabase",
    enablers: &["supabase", "@supabase/supabase-js"],
    config: &["supabase/config.toml"],
    production: &["supabase/functions/[a-zA-Z]*/index.ts"],
    resolve_config: Some(|config, _| {
        let entries = values(config.get("functions"));
        let entries = entries.filter_map(|function| text(function, "entrypoint"));
        let entries = entries.map(|path| file(path).production());
        let patterns = SUPABASE
            .production
            .iter()
            .map(|pattern| production(*pattern));
        patterns.chain(entries).collect()
    }),
    ..super::PLUGIN
};

/// See https://trigger.dev/docs/config/config-file.
pub const TRIGGER_DEV: Plugin = Plugin {
    name: "trigger-dev",
    enablers: &["@trigger.dev/sdk"],
    config: &["trigger.config.{js,cjs,mjs,ts,cts,mts}"],
    production: &[
        "**/trigger/**/*.{ts,tsx,mts,cts,js,jsx,mjs,cjs}",
        TRIGGER_TESTS,
    ],
    resolve_program: Some(|program, _| {
        let mut dirs = ast::collect_values(program, "dirs");
        if dirs.is_empty() {
            dirs.push("**/trigger".to_string());
        }
        let patterns = dirs
            .iter()
            .map(|dir| join(dir, "**/*.{ts,tsx,mts,cts,js,jsx,mjs,cjs}"));
        let patterns = patterns.chain([TRIGGER_TESTS.to_string()]);
        FromProgram::complete(patterns.map(production).collect())
    }),
    ..super::PLUGIN
};

const TRIGGER_TESTS: &str = "!**/*.{test,spec}.{ts,mts,cts,js,mjs,cjs}";

const API: [&str; 4] = [
    "api/**/*.{js,mjs,ts,tsx}",
    "!api/**/{_,.}*",
    "!api/**/{_,.}*/**",
    "!api/**/*.d.ts",
];
const MIDDLEWARE: &str = "middleware.{js,ts}";

/// See https://vercel.com/docs/project-configuration.
pub const VERCEL: Plugin = Plugin {
    name: "vercel",
    enablers: &["@vercel/config", "@vercel/node", "vercel"],
    is_enabled: Some(|project| project.has("vercel.json") || project.has("vercel.toml")),
    config: &["vercel.{json,toml,js,mjs,cjs,ts,mts}"],
    production: &[API[0], API[1], API[2], API[3], MIDDLEWARE],
    resolve_config: Some(resolve_vercel),
    // `export const config` in `vercel.ts`.
    resolve_program: Some(
        |program, file| match ast::exported(program, file, "config") {
            Some(config) => FromProgram::complete(resolve_vercel(&config, file)),
            None => FromProgram {
                inputs: Vec::new(),
                is_complete: false,
            },
        },
    ),
    ..super::PLUGIN
};

fn resolve_vercel(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let config = config.get("config").unwrap_or(config);
    let dir = file.project.dir;
    let mut inputs = file.optional_commands_in(dir, text(config, "ignoreCommand"));
    let builds = items(config.get("builds"));
    if !builds.is_empty() {
        // Only these are deployed.
        let is_static = |build: &&Value| {
            text(build, "use").is_some_and(|name| name.starts_with("@vercel/static"))
        };
        let builds = builds.iter().filter(|build| !is_static(build));
        inputs.extend(
            builds
                .filter_map(|build| text(build, "src"))
                .map(production),
        );
        return inputs;
    }
    inputs.extend(file.optional_commands_in(dir, text(config, "installCommand")));
    let commands = ["buildCommand", "devCommand"].into_iter();
    inputs.extend(file.commands_in(dir, commands.filter_map(|key| text(config, key))));
    let framework = text(config, "framework").unwrap_or_default();
    // These don't have functions in `api`.
    let others = [
        "bun",
        "node",
        "react-router",
        "redwoodjs",
        "remix",
        "storybook",
    ];
    if !others.contains(&framework) {
        inputs.extend(API.map(production));
    }
    match config.pointer("/proxy/entrypoint").and_then(Value::as_str) {
        Some(proxy) => inputs.push(production(proxy)),
        None if framework != "storybook" => inputs.push(production(MIDDLEWARE)),
        None => {}
    }
    let included = values(config.get("functions"));
    let included = included.filter_map(|options| text(options, "includeFiles"));
    inputs.extend(included.map(production));
    inputs
}

/// See https://developers.cloudflare.com/workers/wrangler/configuration.
pub const WRANGLER: Plugin = Plugin {
    name: "wrangler",
    enablers: &["wrangler"],
    config: &["wrangler.{json,jsonc,toml}"],
    production: &["functions/**/*.{js,jsx,mjs,ts,tsx}"],
    resolve_config: Some(|config, file| {
        let main = match text(config, "main") {
            Some(path) => super::file(path).production(),
            None => production(WRANGLER.production[0]).within(file.dir()),
        };
        let build = config.get("build").unwrap_or(&Value::Null);
        let dir = join(file.project.dir, text(build, "cwd").unwrap_or_default());
        let mut inputs = file.optional_commands_in(&dir, text(build, "command"));
        inputs.push(main);
        inputs
    }),
    ..super::PLUGIN
};
