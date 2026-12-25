//! Tools that build the code: what they start with, and the packages in their
//! configuration.

use oxc_ast::ast::Program;
use serde_json::Value;

use super::{
    ast::{instance_options, values_of},
    babel, is_internal, names, one_or_more, texts,
    vite::{find_aliases, root_alias},
    ConfigFile, FromProgram, Input, Plugin, Project, PLUGIN,
};
use crate::{
    project::{
        inputs::Kind,
        path::{extension, join},
    },
    value::strings,
};

/// The files in the values of a property, wherever the configuration has it.
fn entries(program: &Program, file: &ConfigFile, key: &str) -> FromProgram {
    let values = values_of(program, file, key);
    let paths = values.iter().flat_map(|value| texts(Some(value)));
    FromProgram {
        inputs: paths.map(|path| Input::entry(path).production()).collect(),
        is_complete: true,
    }
}

pub const ROLLUP: Plugin = Plugin {
    name: "rollup",
    enablers: &["rollup"],
    config: &["rollup.config.{js,cjs,mjs,ts}"],
    resolve_program: Some(|program, file| entries(program, file, "input")),
    ..PLUGIN
};

pub const ROLLDOWN: Plugin = Plugin {
    name: "rolldown",
    enablers: &["rolldown"],
    config: &["rolldown.config.{js,cjs,mjs,ts,cts,mts}"],
    ..ROLLUP
};

pub const ESBUILD: Plugin = Plugin {
    name: "esbuild",
    enablers: &["esbuild"],
    config: &[
        "esbuild.config.{js,mjs,cjs,ts,mts,cts}",
        "esbuild.{js,mjs,cjs,ts,mts,cts}",
    ],
    resolve_program: Some(|program, file| {
        let mut found = entries(program, file, "entryPoints");
        for input in &mut found.inputs {
            input.name = join(file.dir(), &input.name);
        }
        found
    }),
    ..PLUGIN
};

pub const RSLIB: Plugin = Plugin {
    name: "rslib",
    enablers: &["@rslib/core"],
    config: &["rslib*.config.{mjs,ts,js,cjs,mts,cts}"],
    resolve_program: Some(|program, file| entries(program, file, "entry")),
    ..PLUGIN
};

pub const TSUP: Plugin = Plugin {
    name: "tsup",
    enablers: &["tsup"],
    config: &["tsup.config.{js,ts,cjs,mjs,cts,mts,json}", "package.json"],
    resolve_program: Some(|program, file| entries(program, file, "entry")),
    resolve_config: Some(|config, _| find_built(config)),
    ..PLUGIN
};

pub const TSDOWN: Plugin = Plugin {
    name: "tsdown",
    enablers: &["tsdown"],
    config: &["tsdown.config.{ts,mts,cts,js,mjs,cjs,json}", "package.json"],
    resolve_program: Some(|program, file| {
        let mut found = entries(program, file, "entry");
        let external = values_of(program, file, "neverBundle");
        let external = external.iter().flat_map(|names| strings(Some(names)));
        let external = external.map(|name| Input::package(name).optional(true));
        found.inputs.extend(external);
        found
    }),
    ..TSUP
};

/// What the options of tsup and tsdown build.
pub fn find_built(config: &Value) -> Vec<Input> {
    let mut inputs = Vec::new();
    for config in one_or_more(config) {
        let entries = texts(config.get("entry")).into_iter();
        inputs.extend(entries.map(|path| Input::entry(path).production()));
        let external = strings(config.pointer("/deps/neverBundle")).into_iter();
        inputs.extend(external.map(|name| Input::package(name).optional(true)));
    }
    inputs
}

pub const UNBUILD: Plugin = Plugin {
    name: "unbuild",
    enablers: &["unbuild"],
    config: &["build.config.{js,cjs,mjs,ts,mts,cts,json}"],
    resolve_config: Some(|config, _| {
        let entries = one_or_more(config)
            .iter()
            .filter_map(|item| item.get("entries"));
        let entries = entries.flat_map(one_or_more);
        let patterns = entries.flat_map(|entry| match entry {
            Value::String(path) => files_of(path, &Value::Null),
            _ => {
                let path = entry.get("input").and_then(Value::as_str);
                path.map_or(Vec::new(), |path| files_of(path, entry))
            }
        });
        let patterns = patterns.map(|pattern| Input::entry(pattern).production());
        patterns.collect()
    }),
    ..PLUGIN
};

/// The builder "mkdist" takes a directory, and is the default for one.
fn files_of(path: &str, entry: &Value) -> Vec<String> {
    let is_dir = match entry.get("builder").and_then(Value::as_str) {
        Some(builder) => builder == "mkdist",
        None => path.ends_with('/'),
    };
    if !is_dir {
        return vec![path.to_string()];
    }
    let patterns = match entry.get("pattern") {
        Some(patterns) => strings(Some(patterns)),
        None => vec!["**"],
    };
    let within = |pattern: &str| match pattern.strip_prefix('!') {
        Some(pattern) => format!("!{}", join(path, pattern)),
        None => join(path, pattern),
    };
    let ignored = strings(entry.pointer("/globOptions/ignore")).into_iter();
    let ignored = ignored.map(|pattern| format!("!{}", join(path, pattern)));
    let patterns = patterns.into_iter().map(within);
    patterns.chain(ignored).collect()
}

pub const PRECONSTRUCT: Plugin = Plugin {
    name: "preconstruct",
    enablers: &["@preconstruct/cli"],
    config: &["package.json"],
    resolve_config: Some(|config, _| {
        let entries = strings(config.get("entrypoints")).into_iter();
        let entries = entries.map(|path| Input::entry(join("src", path)).production());
        entries.collect()
    }),
    ..PLUGIN
};

pub const PARCEL: Plugin = Plugin {
    name: "parcel",
    enablers: &["parcel", "@parcel/core"],
    config: &[".parcelrc"],
    resolve_config: Some(|config, _| {
        let keys = [
            "extends",
            "resolvers",
            "transformers",
            "bundler",
            "namers",
            "runtimes",
            "packagers",
            "optimizers",
            "compressors",
            "reporters",
            "validators",
        ];
        let modules = keys.into_iter().flat_map(|key| texts(config.get(key)));
        let modules = modules.filter(|name| *name != "...");
        modules.map(Input::module).collect()
    }),
    resolve: Some(|project| {
        let targets = project.manifest.get("targets").and_then(Value::as_object);
        let targets = targets.into_iter().flat_map(|targets| targets.values());
        let sources = targets.map(|target| target.get("source"));
        let sources = [project.manifest.get("source")].into_iter().chain(sources);
        let entries = sources.flat_map(strings);
        let entries = entries.map(|path| Input::entry(path).production());
        entries.chain([root_alias(project.root, None)]).collect()
    }),
    ..PLUGIN
};

pub const SWC: Plugin = Plugin {
    name: "swc",
    enablers: &["@swc/core"],
    config: &[".swcrc"],
    resolve_config: Some(|config, file| {
        let dir = file.project.dir;
        let mut inputs = Vec::new();
        for config in one_or_more(config) {
            let plugins = swc_plugins(config).into_iter();
            inputs.extend(plugins.map(|input| input.within(dir)));
            let helpers = config.pointer("/jsc/externalHelpers");
            if helpers == Some(&Value::Bool(true)) {
                inputs.push(Input::package("@swc/helpers").within(dir).production());
            }
        }
        inputs
    }),
    ..PLUGIN
};

fn swc_plugins(config: &Value) -> Vec<Input> {
    let plugins = names(config.pointer("/jsc/experimental/plugins"));
    plugins.into_iter().map(Input::module).collect()
}

pub const NITRO: Plugin = Plugin {
    name: "nitro",
    enablers: &["nitropack", "nitro"],
    config: &["nitro.config.{js,cjs,mjs,ts,cts,mts}"],
    production: &[
        "server.{js,mjs,ts}",
        "api/**/*.ts",
        "routes/**/*.ts",
        "middleware/**/*.ts",
        "plugins/**/*.ts",
        ".nitro/types/*.d.ts",
    ],
    resolve_config: Some(|config, file| {
        let get = |key, default| config.get(key).and_then(Value::as_str).unwrap_or(default);
        let base = join(file.dir(), get("srcDir", "."));
        let mut inputs = vec![Input::entry(".nitro/types/*.d.ts").production()];
        let patterns = [
            get("serverEntry", "server.{js,mjs,ts}").to_string(),
            join(get("apiDir", "api"), "**/*.ts"),
            join(get("routesDir", "routes"), "**/*.ts"),
            "middleware/**/*.ts".to_string(),
            "plugins/**/*.ts".to_string(),
        ];
        let patterns = patterns.iter().map(|pattern| join(&base, pattern));
        inputs.extend(patterns.map(|pattern| Input::entry(pattern).production()));

        let to_file = |path: &str, dir: &str| {
            let of_source = ["~/", "@/"].iter().find_map(|mark| path.strip_prefix(mark));
            let of_root = ["~~/", "@@/"]
                .iter()
                .find_map(|mark| path.strip_prefix(mark));
            let path = match (of_root, of_source) {
                (Some(path), _) => join(file.dir(), path),
                (_, Some(path)) => join(&base, path),
                _ => join(dir, path),
            };
            Input::new(Kind::File, path).production()
        };
        let handlers = config.get("handlers").and_then(Value::as_array);
        let handlers = handlers.into_iter().flatten();
        let handlers = handlers.filter_map(|handler| handler.get("handler")?.as_str());
        let files = strings(config.get("errorHandler"))
            .into_iter()
            .chain(handlers);
        inputs.extend(files.map(|path| to_file(path, file.dir())));
        let plugins = strings(config.get("plugins")).into_iter();
        inputs.extend(plugins.map(|path| to_file(path, &base)));
        let modules = names(config.get("modules")).into_iter();
        inputs.extend(modules.map(Input::module));
        inputs
    }),
    resolve: Some(|_| {
        vec![Input::new(
            Kind::Ignore("ignoreUnresolved"),
            "^#nitro-internal-",
        )]
    }),
    ..PLUGIN
};

pub const WEBPACK: Plugin = Plugin {
    name: "webpack",
    enablers: &["webpack", "webpack-cli"],
    config: &["webpack.config.{js,ts,mjs,cjs,mts,cts}"],
    resolve_program: Some(provided),
    resolve_config: Some(|config, file| {
        let mut inputs = find_in_webpack(config, file);
        inputs.push(Input::package("webpack-cli").optional(true));
        // One of these makes Node.js understand the configuration.
        let loaders: &[&str] = match extension(file.path) {
            ".ts" => &[
                "ts-node",
                "sucrase",
                "@babel/register",
                "esbuild-register",
                "@swc/register",
            ],
            ".cts" => &["ts-node"],
            _ => &[],
        };
        let loaders = loaders.iter();
        inputs.extend(loaders.map(|name| Input::package(*name).optional(true)));
        inputs
    }),
    ..PLUGIN
};

pub const RSPACK: Plugin = Plugin {
    name: "rspack",
    enablers: &["@rspack/core"],
    config: &["rspack.config*.{js,ts,mjs,mts,cjs,cts}"],
    resolve_config: Some(find_in_webpack),
    ..WEBPACK
};

/// `new ProvidePlugin({ $: "jquery" })` adds imports to the code.
fn provided(program: &Program, file: &ConfigFile) -> FromProgram {
    let options = instance_options(program, file, "ProvidePlugin");
    let modules = options.iter().filter_map(Value::as_object);
    let modules = modules.flat_map(|modules| modules.values());
    let modules = modules.filter_map(|module| strings(Some(module)).first().copied());
    FromProgram {
        inputs: modules
            .map(|name| Input::module(name).production())
            .collect(),
        is_complete: false,
    }
}

fn find_in_webpack(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let mut inputs = Vec::new();
    for config in one_or_more(config) {
        for rule in rules_of(config.pointer("/module/rules")) {
            inputs.extend(find_loaders(rule));
        }
        let context = config.get("context").and_then(Value::as_str);
        let dir = join(file.project.dir, context.unwrap_or("."));
        let mut entries = entries_of(config.get("entry"));
        if entries.is_empty() && context.is_some() {
            entries.push("./src/index");
        }
        if entries.iter().any(|path| path.ends_with(".html")) {
            let roots = config
                .pointer("/resolve/roots")
                .map(|roots| strings(Some(roots)));
            let roots = roots.unwrap_or_else(|| vec![&dir]);
            let roots = roots.iter().map(|root| join(root, "*")).collect();
            inputs.push(Input::new(Kind::Alias(roots), "/*").within(&dir));
        }
        inputs.extend(entries.iter().map(|path| {
            let is_file = is_internal(path) || path.starts_with('#');
            let input = match is_file {
                true => Input::new(Kind::File, *path).within(&dir),
                false => Input::module(*path),
            };
            input.production()
        }));
        for key in ["/resolve/alias", "/resolveLoader/alias"] {
            inputs.extend(find_aliases(config.pointer(key), file.dir()));
        }
    }
    inputs
}

/// Each entry is a path, a list, or an object with those as `import`.
fn entries_of(entry: Option<&Value>) -> Vec<&str> {
    match entry {
        Some(Value::Object(map)) => {
            let values = map.values();
            let values = values.map(|value| value.get("import").unwrap_or(value));
            values.flat_map(|value| strings(Some(value))).collect()
        }
        entry => strings(entry),
    }
}

fn rules_of(rules: Option<&Value>) -> Vec<&Value> {
    let rules = rules.and_then(Value::as_array).into_iter().flatten();
    let rules = rules.filter(|rule| rule.is_object());
    let with_nested = rules.flat_map(|rule| {
        let nested = ["oneOf", "rules"].into_iter();
        let nested = nested.flat_map(|key| rules_of(rule.get(key)));
        [rule].into_iter().chain(nested)
    });
    with_nested.collect()
}

fn find_loaders(rule: &Value) -> Vec<Input> {
    let mut inputs = Vec::new();
    let used = rule
        .get("use")
        .map_or(std::slice::from_ref(rule), one_or_more);
    for item in used {
        let loader = item.as_str().or_else(|| item.get("loader")?.as_str());
        // They can be `a-loader?option!b-loader`.
        let loaders = loader.into_iter().flat_map(|loader| loader.split('!'));
        for loader in loaders {
            let name = loader.split('?').next().unwrap_or(loader);
            let is_built_in = name.starts_with("builtin:");
            if !name.is_empty() && !is_built_in {
                inputs.push(Input::module(name));
            }
            let Some(options) = item.get("options").or_else(|| rule.get("options")) else {
                continue;
            };
            if name.contains("babel-loader") {
                inputs.extend(babel::find_dependencies(options, true));
            } else if name.contains("swc-loader") {
                inputs.extend(swc_plugins(options));
            }
        }
    }
    inputs
}

pub const RSBUILD: Plugin = Plugin {
    name: "rsbuild",
    enablers: &["@rsbuild/core"],
    config: &["rsbuild*.config.{mjs,ts,js,cjs,mts,cts}"],
    resolve_program: Some(provided),
    resolve_config: Some(|config, file| {
        let root = config.get("root").and_then(Value::as_str);
        let root = join(file.project.dir, root.unwrap_or("."));
        let environments = config.get("environments").and_then(Value::as_object);
        let environments = environments.into_iter().flat_map(|map| map.values());
        let mut inputs = Vec::new();
        for config in [config].into_iter().chain(environments) {
            let mut entries = entries_of(config.pointer("/source/entry"));
            entries.extend(strings(config.pointer("/source/preEntry")));
            let entries = entries.into_iter();
            inputs.extend(entries.map(|path| Input::entry(join(&root, path)).production()));
            for aliases in ["/resolve/alias", "/source/alias"] {
                let aliases = config.pointer(aliases).map_or(&[][..], one_or_more).iter();
                inputs.extend(aliases.flat_map(|aliases| find_aliases(Some(aliases), file.dir())));
            }
            let options = config.pointer("/tools/swc");
            inputs.extend(options.into_iter().flat_map(swc_plugins));
            let options = config.pointer("/tools/rspack");
            inputs.extend(
                options
                    .into_iter()
                    .flat_map(|own| find_in_webpack(own, file)),
            );
        }
        inputs
    }),
    ..PLUGIN
};

const PAGES: &str = "**/*.{js,jsx,ts,tsx}";
const NOT_PAGES: &[&str] = &["!**/_[^_]*", "!public/**", "!**/*.d.ts"];

pub const RSPRESS: Plugin = Plugin {
    name: "rspress",
    enablers: &["@rspress/core", "rspress"],
    config: &["rspress.config.{js,ts,mjs,mts,cjs,cts}"],
    production: &[
        "docs/**/*.{js,jsx,ts,tsx}",
        "!docs/**/_[^_]*",
        "!docs/public/**",
        "!docs/**/*.d.ts",
        "theme/index.{js,jsx,ts,tsx,mjs}",
    ],
    resolve_config: Some(|config, file| {
        let dir = file.project.dir;
        let get = |key, default| {
            let value = config.get(key).and_then(Value::as_str);
            join(dir, value.unwrap_or(default))
        };
        let docs = get("root", "docs");
        let theme = get("themeDir", "theme");
        let list = |path: &str| strings(config.pointer(path));
        let entry = |pattern: &str| Input::entry(pattern).within(&docs).production();
        let mut inputs = vec![entry(PAGES)];
        inputs.extend(NOT_PAGES.iter().map(|pattern| entry(pattern)));
        inputs.extend(list("/route/include").into_iter().map(entry));
        let excluded = list("/route/exclude").into_iter();
        let excluded = excluded.map(|pattern| format!("!{}", pattern.trim_start_matches('!')));
        inputs.extend(excluded.map(|pattern| entry(&pattern)));
        let index = "index.{js,jsx,ts,tsx,mjs}";
        inputs.push(Input::entry(index).within(&theme).production());
        inputs.push(Input::new(
            Kind::Alias(vec![join(&theme, "index")]),
            "@theme",
        ));
        inputs.push(Input::new(Kind::Alias(vec![join(&theme, "*")]), "@theme/*"));
        let mut modules = list("/globalStyles");
        modules.extend(names(config.get("globalUIComponents")));
        modules.extend(list("/markdown/globalComponents"));
        modules.extend(list("/search/searchHooks"));
        let modules = modules.into_iter();
        inputs.extend(modules.map(|path| Input::module(path).within(dir).production()));
        let build = config.get("builderConfig").into_iter();
        let resolve = RSBUILD.resolve_config.into_iter();
        inputs.extend(
            resolve.flat_map(|resolve| build.clone().flat_map(move |own| resolve(own, file))),
        );
        inputs
    }),
    resolve: Some(|_: &Project| {
        let peers = ["react", "react-dom"];
        let peers = peers.map(|name| Input::package(name).optional(true).production());
        let theme = Input::new(
            Kind::Ignore("ignoreDependencies"),
            "^@theme(-original)?(/|$)",
        );
        peers.into_iter().chain([theme]).collect()
    }),
    ..PLUGIN
};
