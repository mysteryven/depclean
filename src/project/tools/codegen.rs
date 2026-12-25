//! Databases and schemas, and what is generated from them.

use std::path::Path;

use oxc_ast::ast::Program;
use serde_json::Value;

use super::{
    ast, file, is_internal, items, lists, table::find, text, values, ConfigFile, Input, Project,
};
use crate::{
    project::{
        glob::is_glob,
        path::{extension, join},
    },
    value::strings,
};

/// See https://www.prisma.io/docs/orm/reference/prisma-config-reference.
pub fn prisma(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let seed = text(config, "seed").or_else(|| text(config.get("migrations")?, "seed"));
    let mut inputs = file.commands_in(file.project.dir, seed);
    match text(config, "schema") {
        Some(path) if Path::new(&join(file.dir(), path)).is_dir() => {
            inputs.push(Input::entry(join(path, "**/*.prisma")).within(file.dir()));
        }
        Some(path) => inputs.push(super::file(path).within(file.dir())),
        None => inputs.extend(PRISMA_SCHEMAS.iter().map(|path| Input::entry(*path))),
    }
    inputs
}

pub const PRISMA_SCHEMAS: &[&str] = &["{,prisma/}schema.prisma"];

/// See https://orm.drizzle.team/docs/drizzle-config-file.
pub fn drizzle(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let schemas = strings(config.get("schema")).into_iter().map(|path| {
        let is_dir = file.project.has(path) && !Path::new(&join(file.project.dir, path)).is_file();
        let path = match is_dir {
            true => join(path, "*.{ts,js,cjs,mjs,mts,cts}"),
            false => path.to_string(),
        };
        Input::entry(path).production()
    });
    schemas.collect()
}

const KNEX_DRIVERS: &[&str] = &[
    "better-sqlite3",
    "mysql",
    "mysql2",
    "oracledb",
    "pg",
    "sqlite3",
    "tedious",
];

/// The packages for a `client`.
fn knex_packages(client: &str) -> &'static [&'static str] {
    match client.to_lowercase().as_str() {
        "pg" | "postgres" | "postgresql" | "cockroachdb" | "redshift" => &["pg"],
        "mysql" => &["mysql", "mysql2"],
        "mysql2" => &["mysql2"],
        "sqlite3" => &["sqlite3"],
        "better-sqlite3" => &["better-sqlite3"],
        "mssql" | "tedious" => &["tedious"],
        "oracledb" | "oracle" => &["oracledb"],
        _ => &[],
    }
}

/// See https://knexjs.org/guide/migrations.html#knexfile-js.
pub fn knex(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let mut inputs = Vec::new();
    // It can be for one environment, or have one for each.
    for config in [config].into_iter().chain(values(Some(config))) {
        let packages = text(config, "client").map_or(&[][..], knex_packages);
        let packages = packages.iter().map(|name| Input::package(*name));
        inputs.extend(packages.map(|input| input.production().optional(true)));
        for options in ["migrations", "seeds"]
            .iter()
            .filter_map(|key| config.get(key))
        {
            let mut extensions = strings(options.get("loadExtensions"));
            if extensions.is_empty() {
                extensions.extend([".js", ".cjs", ".ts"]);
            }
            for dir in strings(options.get("directory")) {
                let patterns = extensions
                    .iter()
                    .map(|extension| format!("{dir}/*{extension}"));
                inputs.extend(patterns.map(|path| Input::entry(path).within(file.dir())));
            }
        }
    }
    inputs
}

pub fn knex_defaults(_: &Project) -> Vec<Input> {
    let drivers = KNEX_DRIVERS.iter().map(|name| Input::package(*name));
    let drivers = drivers.map(|input| input.production().optional(true));
    drivers.collect()
}

/// See https://mikro-orm.io/docs/configuration.
pub fn mikro_orm(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let project = file.project.dir;
    if file.name() == "package.json" {
        let paths = strings(config.get("configPaths")).into_iter();
        let paths = paths.map(|path| Input::config("mikro-orm", path).within(project));
        return paths.collect();
    }
    let configs = config
        .as_array()
        .map_or(std::slice::from_ref(config), Vec::as_slice);
    configs
        .iter()
        .flat_map(|config| find_in_mikro_orm(config, project))
        .collect()
}

fn find_in_mikro_orm(config: &Value, project: &str) -> Vec<Input> {
    let dir = join(project, text(config, "baseDir").unwrap_or_default());
    let mut entities = strings(config.get("entities"));
    entities.extend(strings(config.get("entitiesTs")));
    let entities =
        entities
            .into_iter()
            .map(|path| match is_glob(path) || !extension(path).is_empty() {
                true => path.to_string(),
                false => join(path, "**/*.{js,cjs,mjs,ts,cts,mts}"),
            });
    let mut patterns: Vec<String> = entities.collect();
    let null = &Value::Null;
    let migrations = config.get("migrations").unwrap_or(null);
    let seeder = config.get("seeder").unwrap_or(null);
    for (options, default, files) in [
        (migrations, "./migrations", "!(*.d).{js,ts,cjs}"),
        (seeder, "./seeders", "!(*.d).{js,ts}"),
    ] {
        if options.get("migrationsList").is_some() {
            continue;
        }
        let path = text(options, "pathTs").or_else(|| text(options, "path"));
        let files = text(options, "glob").unwrap_or(files);
        patterns.push(join(path.unwrap_or(default), files));
    }
    let inputs = patterns
        .into_iter()
        .map(|path| Input::entry(path).production().within(&dir));
    inputs.collect()
}

/// See https://payloadcms.com/docs/configuration/overview.
pub fn payload(config: &Value, _: &ConfigFile) -> Vec<Input> {
    let own = config
        .pointer("/admin/importMap/importMapFile")
        .and_then(Value::as_str);
    let admin = config.pointer("/routes/admin").and_then(Value::as_str);
    let default = format!("app/(payload){}/importMap.js", admin.unwrap_or("/admin"));
    let paths = match own {
        Some(path) => vec![path.to_string()],
        None => vec![format!("./{default}"), format!("./src/{default}")],
    };
    paths
        .into_iter()
        .map(|path| Input::module(path).optional(true))
        .collect()
}

/// See https://www.sanity.io/docs/cli-reference/cli-config.
pub fn sanity(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let mut inputs = vec![
        Input::entry(find("sanity").entry[0]),
        Input::entry(find("sanity").production[0]).production(),
    ];
    if file.project.has_entry("sanity") {
        inputs.clear();
    }
    let app = config
        .get("app")
        .map(|app| text(app, "entry").unwrap_or("./src/App"));
    let app = app.or_else(|| text(config, "entry"));
    inputs.extend(app.map(|path| super::file(path).production()));
    inputs
}

/// See https://docs.convex.dev/production/project-configuration.
pub fn convex(config: &Value, _: &ConfigFile) -> Vec<Input> {
    let dir = text(config, "functions").unwrap_or("convex");
    vec![Input::entry(join(dir, "**/*.{js,ts}")).production()]
}

/// See https://relay.dev/docs/guides/compiler/.
pub fn relay(config: &Value, _: &ConfigFile) -> Vec<Input> {
    let projects = match config.get("projects") {
        Some(projects) => values(Some(projects)).collect(),
        None => vec![config],
    };
    let patterns = projects
        .into_iter()
        .map(|project| match text(project, "artifactDirectory") {
            Some(dir) => join(dir, "**"),
            None => "**/__generated__/*".to_string(),
        });
    patterns
        .map(|path| Input::entry(path).production())
        .collect()
}

/// See https://orval.dev/reference/configuration/overview.
pub fn orval(program: &Program, file: &ConfigFile) -> Vec<Input> {
    let mut paths = ast::collect_values(program, "path");
    paths.extend(ast::collect_values(program, "transformer"));
    let mut dirs = vec![file.dir().to_string()];
    let own = ast::collect_values(program, "workspace").into_iter();
    dirs.extend(own.map(|dir| join(file.dir(), &dir)));
    let inputs = dirs.iter().flat_map(|dir| {
        let paths = paths.iter();
        paths.map(|path| Input::entry(path).within(dir))
    });
    inputs.collect()
}

/// See https://the-guild.dev/graphql/codegen/docs/config-reference/codegen-config.
pub fn graphql_codegen(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let mut configs = vec![config];
    configs.extend(config.pointer("/extensions/codegen"));
    let projects = values(config.get("projects"));
    configs.extend(projects.filter_map(|project| project.pointer("/extensions/codegen")));
    let inputs = configs
        .into_iter()
        .flat_map(|config| find_in_codegen(config, file));
    inputs.collect()
}

fn find_in_codegen(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let project = file.project;
    let mut inputs = Vec::new();
    let mut hooks: Vec<&str> = values(config.get("hooks"))
        .flat_map(|hook| strings(Some(hook)))
        .collect();
    let outputs = config.get("generates").and_then(Value::as_object);
    for (path, output) in outputs.into_iter().flatten() {
        let preset = text(output, "preset");
        inputs.push(find_codegen_output(path, output, file.dir()));
        inputs.extend(preset.map(|name| match name {
            name if is_internal(name) => Input::module(name).within(project.dir),
            name if name.starts_with('@') => Input::package(name),
            name => Input::package(format!(
                "@graphql-codegen/{}-preset",
                name.trim_end_matches("-preset")
            )),
        }));
        // Each is a name, or an object with options for some.
        let plugins = match output.get("plugins") {
            Some(plugins) => items(Some(plugins)),
            None if preset.is_some() => &[],
            None => output
                .as_array()
                .map_or(std::slice::from_ref(output), Vec::as_slice),
        };
        for plugin in plugins {
            let named = plugin.as_object().into_iter().flat_map(|map| map.keys());
            for name in named.map(String::as_str).chain(plugin.as_str()) {
                let name = codegen_package(name, project.manifest);
                inputs.push(match is_internal(&name) {
                    true => super::file(name).within(project.dir),
                    false => Input::package(name),
                });
            }
        }
        let own = ["beforeOneFileWrite", "afterOneFileWrite"].into_iter();
        let own = own.filter_map(|key| output.get("hooks")?.get(key));
        hooks.extend(own.flat_map(|hook| strings(Some(hook))));
    }
    inputs.extend(file.commands_in(project.dir, hooks));
    inputs
}

fn find_codegen_output(path: &str, output: &Value, dir: &str) -> Input {
    let preset = text(output, "preset").unwrap_or_default();
    if preset.contains("near-operation-file") {
        let null = &Value::Null;
        let options = output.get("presetConfig").unwrap_or(null);
        // It's relative to each document.
        let folder = join("", text(options, "folder").unwrap_or_default());
        let folder = folder.trim_start_matches("../").trim_start_matches("..");
        let extension = text(options, "extension").unwrap_or(".generated.ts");
        let is_split = options.get("filePerOperation") == Some(&Value::Bool(true));
        let name = text(options, "fileName").filter(|_| !is_split);
        let name = format!("{}{extension}", name.unwrap_or("*"));
        let pattern = join(&join(&join(path, "**"), folder), &name);
        return Input::entry(pattern).production().within(dir);
    }
    match path.ends_with('/') {
        true => Input::entry(format!("{path}**")).production().within(dir),
        false => file(path).production().within(dir),
    }
}

/// The package for the short name of a plugin.
fn codegen_package(name: &str, manifest: &Value) -> String {
    if name.starts_with('@') || name.contains("codegen-") || is_internal(name) {
        return name.to_string();
    }
    let own = format!("@graphql-codegen/{name}");
    let candidates = [
        own.clone(),
        format!("{own}-template"),
        format!("{own}-plugin"),
        format!("graphql-codegen-{name}"),
        format!("graphql-codegen-{name}-template"),
        format!("graphql-codegen-{name}-plugin"),
        format!("codegen-{name}"),
        format!("codegen-{name}-template"),
        name.to_string(),
    ];
    let is_listed = |id: &String| id != "typescript" && lists(manifest, id);
    candidates.into_iter().find(is_listed).unwrap_or(own)
}
