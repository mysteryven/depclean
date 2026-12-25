//! Frameworks and tools for programs, extensions and documentation.

use std::path::Path;

use oxc_ast::ast::Program;
use regex::Regex;
use serde_json::Value;

use super::{
    ast, file, is_internal, items, quote, table::find, text, values, vite::root_alias, ConfigFile,
    Input, Project,
};
use crate::{project::path::join, value::strings};

fn production(pattern: impl Into<String>) -> Input {
    Input::entry(pattern).production()
}

/// See https://docs.nestjs.com/cli/monorepo#global-compiler-options.
pub fn nest(config: &Value, _: &ConfigFile) -> Vec<Input> {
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
        let paths = source.map(|dir| [join(dir, entry), entry.to_string()]);
        let paths = paths.into_iter().flatten();
        inputs.extend(paths.map(|path| production(format!("{path}.{{js,ts}}"))));
    }
    inputs
}

/// See https://flueframework.com/docs/reference/configuration/.
pub fn flue(config: &Value, config_file: &ConfigFile) -> Vec<Input> {
    let dir = config_file.dir();
    let mut roots = [".flue", "src"].iter().map(|name| join(dir, name));
    let root = roots.find(|root| Path::new(root).is_dir());
    let root = root.as_deref().unwrap_or(dir);
    let default = |name: &str| production(format!("{name}.{{ts,mts,js,mjs}}")).within(root);
    let files = ["app", "db", "cloudflare"].into_iter();
    let files = files.map(|name| match text(config, name) {
        Some(path) => file(path).production().within(dir),
        None => default(name),
    });
    let agents = text(config, "agents").map(|pattern| production(pattern).within(root));
    let agents = agents.unwrap_or_else(|| default("{agent,agents/*,agents/*/agent}"));
    files.chain([agents]).collect()
}

/// See https://oclif.io/docs/configuring_your_cli.
pub fn oclif(config: &Value, _: &ConfigFile) -> Vec<Input> {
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
}

/// See https://typedoc.org/documents/Options.Configuration.html.
pub fn typedoc(config: &Value, file: &ConfigFile) -> Vec<Input> {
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
}

/// See https://developers.raycast.com/information/manifest.
pub fn raycast_defaults(project: &Project) -> Vec<Input> {
    let mut inputs = Vec::new();
    for (key, dir) in [("commands", "src"), ("tools", "src/tools")] {
        let names = items(project.manifest.get(key)).iter();
        let names = names.filter_map(|item| text(item, "name"));
        inputs.extend(names.map(|name| production(format!("{dir}/{name}.{{js,jsx,ts,tsx}}"))));
    }
    inputs
}

/// See https://wxt.dev/guide/essentials/project-structure.html.
pub fn wxt(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let root = join(file.project.dir, text(config, "root").unwrap_or_default());
    let source = join(&root, text(config, "srcDir").unwrap_or_default());
    let entries = join(
        &source,
        text(config, "entrypointsDir").unwrap_or("entrypoints"),
    );
    let public = text(config, "publicDir").unwrap_or("public");
    let mut inputs = vec![
        production("{*,*/index}.*").within(&entries),
        production("app.config.ts").within(&source),
        root_alias(&root, Some(public)),
    ];
    inputs.extend(
        strings(config.get("modules"))
            .into_iter()
            .map(Input::package),
    );
    inputs
}

/// See https://www.remotion.dev/docs/config.
pub fn remotion(program: &Program, config: &ConfigFile) -> Vec<Input> {
    let entries = ast::method_options(program, config, "setEntryPoint");
    let entries = entries.iter().filter_map(Value::as_str);
    let mut inputs: Vec<Input> = entries
        .map(|path| file(path).production().within(config.project.dir))
        .collect();
    if inputs.is_empty() {
        inputs.push(production(find("remotion").production[0]));
    }
    inputs
}

/// See https://getpino.io/#/docs/transports.
pub fn pino_defaults(project: &Project) -> Vec<Input> {
    let mut names = super::keys(project.manifest, "dependencies");
    names.extend(super::keys(project.manifest, "devDependencies"));
    names.retain(|name| name.starts_with("pino-"));
    let names = names.into_iter().map(Input::package);
    names
        .map(|input| input.production().optional(true))
        .collect()
}

pub const STENCIL_TESTS: &str = "**/*.{spec,e2e}.{ts,tsx}";

/// See https://stenciljs.com/docs/config.
pub fn stencil(program: &Program, config: &ConfigFile) -> Vec<Input> {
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
    let targets = ast::values_of(program, config, "outputTargets");
    let targets = targets.iter().flat_map(|targets| items(Some(targets)));
    let styles = targets.filter(|target| text(target, "type") == Some("global-style"));
    inputs.extend(styles.filter_map(|target| Some(file(text(target, "input")?).production())));
    for name in ["setupFiles", "setupFilesAfterEnv"] {
        inputs.extend(
            ast::collect_values(program, name)
                .into_iter()
                .map(Input::entry),
        );
    }
    let paths = ast::collect_values(program, "tsconfig").into_iter();
    inputs.extend(paths.map(|path| Input::config("typescript", path)));
    inputs
}

/// See https://hardhat.org/docs/reference/configuration.
pub fn hardhat(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let tests = config.pointer("/paths/tests").unwrap_or(&Value::Null);
    let mut dirs = strings(Some(tests));
    if dirs.is_empty() {
        let runners = ["mocha", "nodejs"].into_iter();
        dirs.extend(runners.map(|key| text(tests, key).unwrap_or("test")));
    }
    let mut inputs = Vec::new();
    for root in [file.dir(), file.project.dir] {
        inputs.extend(
            dirs.iter()
                .map(|dir| Input::entry(join(dir, "**/*.{js,cjs,mjs,ts,cts,mts}")).within(root)),
        );
    }
    inputs
}

/// See https://buf.build/docs/configuration/v2/buf-gen-yaml/.
pub fn buf(config: &Value, file: &ConfigFile) -> Vec<Input> {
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
}

pub const MCP_CONFIG: &[&str] = &[
    ".mcp.json",
    ".cursor/mcp.json",
    ".vscode/mcp.json",
    ".codex/config.toml",
];

/// See https://modelcontextprotocol.io/docs/develop/connect-local-servers.
pub fn mcp(config: &Value, file: &ConfigFile) -> Vec<Input> {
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
}

pub fn uses_mcp(project: &Project) -> bool {
    MCP_CONFIG.iter().any(|path| project.has(path))
}

/// What a plugin of OpenClaw has in `package.json` or `openclaw.plugin.json`.
pub fn openclaw(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let mut paths = Vec::new();
    for key in [
        "/extensions",
        "/runtimeExtensions",
        "/setupEntry",
        "/runtimeSetupEntry",
        "/providerCatalogEntry",
        "/channel/configuredState/specifier",
        "/channel/persistedAuthState/specifier",
    ] {
        paths.extend(strings(config.pointer(key)));
    }
    let mut inputs: Vec<Input> = paths.into_iter().map(self::file).collect();
    let hooks = strings(config.get("hooks")).into_iter();
    inputs.extend(hooks.map(|dir| Input::entry(join(dir, "{handler,index}.{ts,js}"))));
    let assets = items(config.pointer("/build/staticAssets")).iter();
    inputs.extend(assets.filter_map(|asset| Some(Input::entry(text(asset, "source")?))));
    let scripts = ["build", "copy"].map(|key| config.get("assetScripts")?.get(key)?.as_str());
    inputs.extend(file.commands(scripts.into_iter().flatten()));
    inputs.into_iter().map(Input::production).collect()
}
