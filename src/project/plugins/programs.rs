//! Frameworks and tools for programs, extensions and documentation.

use regex::Regex;
use serde_json::Value;

use super::{ast, file, is_internal, items, quote, text, values, FromProgram, Input, Kind, Plugin};
use crate::{project::path::join, value::strings};

fn production(pattern: impl Into<String>) -> Input {
    Input::entry(pattern).production()
}

/// See https://docs.nestjs.com/cli/monorepo#global-compiler-options.
pub const NEST: Plugin = Plugin {
    name: "nest",
    enablers: &["@nestjs/*"],
    config: &["{nest-cli,.nestcli,.nest-cli,nest}.json"],
    resolve_config: Some(|config, _| {
        let entry = text(config, "entryFile").unwrap_or("main");
        let source = text(config, "sourceRoot").unwrap_or("src");
        let mut inputs = vec![
            production(join(source, &format!("{entry}.{{js,ts}}"))),
            production(format!("{entry}.{{js,ts}}")),
        ];
        inputs.extend(text(config, "collection").map(Input::module));
        for project in values(config.get("projects")) {
            let source = text(project, "sourceRoot");
            let source = source.filter(|_| text(project, "type") != Some("library"));
            let entry = text(project, "entryFile").unwrap_or(entry);
            inputs.extend(source.map(|dir| production(join(dir, &format!("{entry}.{{js,ts}}")))));
        }
        inputs
    }),
    ..super::PLUGIN
};

/// See https://oclif.io/docs/configuring_your_cli.
pub const OCLIF: Plugin = Plugin {
    name: "oclif",
    enablers: &["oclif", "@oclif/core"],
    config: &["package.json"],
    production: &["{,src/}commands/**/*.{js,mjs,cjs,jsx,ts,tsx,mts,cts}"],
    resolve_config: Some(|config, _| {
        let plugins = strings(config.get("plugins")).into_iter();
        let mut inputs: Vec<Input> = plugins
            .map(|name| Input::package(name).production())
            .collect();
        inputs.extend(
            strings(config.get("devPlugins"))
                .into_iter()
                .map(Input::package),
        );
        for hook in values(config.get("hooks")) {
            let mut paths = strings(Some(hook));
            paths.extend(text(hook, "target"));
            paths.extend(
                items(Some(hook))
                    .iter()
                    .filter_map(|hook| text(hook, "target")),
            );
            // The hooks are compiled.
            inputs.extend(paths.into_iter().map(|path| {
                let path = path.trim_start_matches("./");
                let source = path
                    .strip_prefix("dist/")
                    .or_else(|| path.strip_prefix("lib/"));
                let path = source.map_or(path.to_string(), |path| format!("src/{path}"));
                let path = path.trim_end_matches("js").trim_end_matches(['c', 'm']);
                let path = path.trim_end_matches('.');
                production(format!("{path}.{{js,mjs,cjs,ts,mts,cts}}"))
            }));
        }
        inputs
    }),
    ..super::PLUGIN
};

/// See https://typedoc.org/documents/Options.Configuration.html.
pub const TYPEDOC: Plugin = Plugin {
    name: "typedoc",
    enablers: &["typedoc"],
    config: &[
        "{,.config/}typedoc{,.config}.{js,cjs,mjs,json,jsonc}",
        "package.json",
        "tsconfig.json",
    ],
    manifest_key: Some("typedocOptions"),
    resolve_config: Some(|config, file| {
        let config = match file.name() {
            "tsconfig.json" => config.get("typedocOptions").unwrap_or(&Value::Null),
            _ => config,
        };
        let mut modules = strings(config.get("plugin"));
        let themes = strings(config.get("theme")).into_iter();
        modules.extend(themes.filter(|name| *name != "default"));
        let mut inputs: Vec<Input> = modules.into_iter().map(Input::module).collect();
        let files = ["customCss", "customJs"].into_iter();
        let files = files.filter_map(|key| text(config, key));
        inputs.extend(files.map(|path| super::file(join(file.dir(), path))));
        let extended = strings(config.get("extends")).into_iter();
        inputs.extend(extended.map(|path| match is_internal(path) {
            true => Input::config("typedoc", path),
            false => Input::module(path),
        }));
        inputs
    }),
    ..super::PLUGIN
};

/// See https://developers.raycast.com/information/manifest.
pub const RAYCAST: Plugin = Plugin {
    name: "raycast",
    enablers: &["@raycast/api"],
    resolve: Some(|project| {
        let mut inputs = Vec::new();
        for (key, dir) in [("commands", "src"), ("tools", "src/tools")] {
            let names = items(project.manifest.get(key)).iter();
            let names = names.filter_map(|item| text(item, "name"));
            inputs.extend(names.map(|name| production(format!("{dir}/{name}.{{js,jsx,ts,tsx}}"))));
        }
        inputs
    }),
    ..super::PLUGIN
};

/// See https://wxt.dev/guide/essentials/project-structure.html.
pub const WXT: Plugin = Plugin {
    name: "wxt",
    enablers: &["wxt"],
    config: &["wxt.config.{js,cjs,mjs,ts,cts,mts}"],
    production: &["entrypoints/{*,*/index}.*", "app.config.ts"],
    resolve_config: Some(|config, file| {
        let root = join(file.project.dir, text(config, "root").unwrap_or_default());
        let source = join(&root, text(config, "srcDir").unwrap_or_default());
        let entries = join(
            &source,
            text(config, "entrypointsDir").unwrap_or("entrypoints"),
        );
        let public = join(&root, text(config, "publicDir").unwrap_or("public"));
        let mut inputs = vec![
            production("{*,*/index}.*").within(&entries),
            production("app.config.ts").within(&source),
            Input::new(Kind::Alias(vec![join(&public, "*")]), "/*"),
        ];
        inputs.extend(
            strings(config.get("modules"))
                .into_iter()
                .map(Input::package),
        );
        inputs
    }),
    ..super::PLUGIN
};

/// See https://www.remotion.dev/docs/config.
pub const REMOTION: Plugin = Plugin {
    name: "remotion",
    enablers: &["remotion", "@remotion/cli"],
    config: &["remotion.config.{ts,js}"],
    production: &["{,src/}remotion/index.{ts,tsx,js,mjs}"],
    resolve_program: Some(|program, config| {
        let entries = ast::method_options(program, config, "setEntryPoint");
        let entries = entries.iter().filter_map(Value::as_str);
        let mut inputs: Vec<Input> = entries
            .map(|path| file(path).production().within(config.project.dir))
            .collect();
        if inputs.is_empty() {
            inputs.push(production(REMOTION.production[0]));
        }
        FromProgram::complete(inputs)
    }),
    ..super::PLUGIN
};

/// See https://getpino.io/#/docs/transports.
pub const PINO: Plugin = Plugin {
    name: "pino",
    enablers: &["pino"],
    // Code names transports in options.
    resolve: Some(|project| {
        let mut names = super::keys(project.manifest, "dependencies");
        names.extend(super::keys(project.manifest, "devDependencies"));
        names.retain(|name| name.starts_with("pino-"));
        let names = names.into_iter().map(Input::package);
        names
            .map(|input| input.production().optional(true))
            .collect()
    }),
    ..super::PLUGIN
};

const STENCIL_TESTS: &str = "**/*.{spec,e2e}.{ts,tsx}";

/// See https://stenciljs.com/docs/config.
pub const STENCIL: Plugin = Plugin {
    name: "stencil",
    enablers: &["@stencil/core"],
    config: &["stencil.config.{ts,js}"],
    entry: &[STENCIL_TESTS],
    production: &["src/**/*.tsx"],
    resolve_program: Some(|program, config| {
        let source = ast::collect_values(program, "srcDir").into_iter().next();
        let source = source.unwrap_or_else(|| "src".to_string());
        let mut inputs = vec![
            production(join(&source, "**/*.tsx")).within(config.dir()),
            Input::entry(STENCIL_TESTS),
        ];
        for name in ["globalScript", "globalStyle"] {
            let paths = ast::collect_values(program, name).into_iter();
            inputs.extend(paths.map(|path| file(path).production()));
        }
        for name in ["setupFiles", "setupFilesAfterEnv"] {
            inputs.extend(
                ast::collect_values(program, name)
                    .into_iter()
                    .map(Input::entry),
            );
        }
        let paths = ast::collect_values(program, "tsconfig").into_iter();
        inputs.extend(paths.map(|path| Input::config("typescript", path)));
        FromProgram::complete(inputs)
    }),
    ..super::PLUGIN
};

/// See https://hardhat.org/docs/reference/configuration.
pub const HARDHAT: Plugin =
    Plugin {
        name: "hardhat",
        enablers: &["hardhat"],
        config: &["hardhat.config.{js,cjs,mjs,ts,cts,mts}"],
        entry: &["test/**/*.{js,cjs,mjs,ts,cts,mts}"],
        resolve_config: Some(|config, file| {
            let tests = config.pointer("/paths/tests").unwrap_or(&Value::Null);
            let mut dirs = strings(Some(tests));
            if dirs.is_empty() {
                let runners = ["mocha", "nodejs"].into_iter();
                dirs.extend(runners.map(|key| text(tests, key).unwrap_or("test")));
            }
            let mut inputs = Vec::new();
            for root in [file.dir(), file.project.dir] {
                inputs.extend(dirs.iter().map(|dir| {
                    Input::entry(join(dir, "**/*.{js,cjs,mjs,ts,cts,mts}")).within(root)
                }));
            }
            inputs
        }),
        resolve: Some(|_| vec![Input::package("hardhat")]),
        ..super::PLUGIN
    };

/// See https://buf.build/docs/configuration/v2/buf-gen-yaml/.
pub const BUF: Plugin = Plugin {
    name: "buf",
    enablers: &["@bufbuild/buf", "@bufbuild/protoc-gen-es"],
    config: &["buf.gen.yaml"],
    resolve_config: Some(|config, file| {
        let commands = items(config.get("plugins")).iter().filter_map(|plugin| {
            let command = plugin.get("local").or_else(|| plugin.get("path"));
            let name = text(plugin, "plugin").or_else(|| text(plugin, "name"));
            match (command, name) {
                (Some(command), _) => Some(quote(&strings(Some(command)))),
                (None, Some(name)) if !name.contains('/') => Some(format!("protoc-gen-{name}")),
                _ => None,
            }
        });
        file.optional_commands_in(file.project.dir, commands)
    }),
    ..super::PLUGIN
};

const MCP_CONFIG: &[&str] = &[
    ".mcp.json",
    ".cursor/mcp.json",
    ".vscode/mcp.json",
    ".codex/config.toml",
];

/// See https://modelcontextprotocol.io/docs/develop/connect-local-servers.
pub const MCP: Plugin = Plugin {
    name: "mcp",
    is_enabled: Some(|project| MCP_CONFIG.iter().any(|path| project.has(path))),
    is_root_only: true,
    config: MCP_CONFIG,
    resolve_config: Some(|config, file| {
        let variable = Regex::new(r"\$\{(?:workspaceFolder|CLAUDE_PROJECT_DIR(?::-[^}]*)?)\}");
        let variable = variable.expect("the pattern is valid");
        let expand = |text: &str| variable.replace_all(text, ".").into_owned();
        let keys = ["mcpServers", "servers", "mcp_servers"].into_iter();
        let servers = keys.flat_map(|key| values(config.get(key)));
        let mut inputs = Vec::new();
        for server in servers {
            let Some(command) = text(server, "command") else {
                continue;
            };
            let mut words = vec![command];
            words.extend(strings(server.get("args")));
            let dir = expand(text(server, "cwd").unwrap_or("."));
            let dir = join(file.project.dir, &dir);
            inputs.extend(file.optional_commands_in(&dir, [expand(&words.join(" "))]));
        }
        inputs
    }),
    ..super::PLUGIN
};
