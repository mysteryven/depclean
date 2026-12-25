//! Frameworks for web sites, whose files have fixed places.

use oxc_ast::ast::Program;
use oxc_span::SourceType;
use serde_json::Value;

use super::{
    ast, file, is_internal, items, lists, module_or_package, names, text, values, ConfigFile,
    FromProgram, Input, Plugin, Project,
};
use crate::{
    package::package_name,
    project::{
        inputs::Kind,
        path::{dirname, extension, join},
    },
    scan,
    value::strings,
};

fn production(pattern: impl Into<String>) -> Input {
    Input::entry(pattern).production()
}

fn alias(name: impl Into<String>, target: impl Into<String>) -> Input {
    Input::new(Kind::Alias(vec![target.into()]), name)
}

fn ignore(name: impl Into<String>) -> Input {
    Input::new(Kind::Ignore("ignoreDependencies"), name)
}

/// See https://nextjs.org/docs/app/getting-started/project-structure.
pub const NEXT: Plugin = Plugin {
    name: "next",
    enablers: &["next"],
    config: &["next.config.{js,ts,cjs,mjs,mts}"],
    production: &[
        "{,src/}app/{,[(]*[)]/}{manifest,robots}.{js,ts}",
        "{,src/}app/**/sitemap.{js,ts}",
        "{,src/}app/**/{icon,apple-icon,opengraph-image,twitter-image}.{js,jsx,ts,tsx}",
        "{,src/}{instrumentation,instrumentation-client,middleware,proxy}.{js,jsx,ts,tsx}",
        "{,src/}app/global-{error,not-found}.{js,jsx,ts,tsx}",
        "{,src/}app/**/{default,error,forbidden,loading,not-found,unauthorized}.{js,jsx,ts,tsx}",
        "{,src/}app/**/{layout,page,route,template}.{js,jsx,ts,tsx}",
        "{,src/}pages/**/*.{js,jsx,ts,tsx}",
    ],
    resolve_config: Some(resolve_next),
    resolve: Some(|project| {
        // They come with it.
        let provided = ["client-only", "server-only"].into_iter();
        let provided = provided.filter(|name| !lists(project.manifest, name));
        provided.map(ignore).collect()
    }),
    ..super::PLUGIN
};

fn resolve_next(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let dir = file.dir();
    // Next.js only looks into `src` if the directory isn't next to it.
    let place = |name: &str| {
        let is_dir = |path: &str| std::path::Path::new(&join(dir, path)).is_dir();
        match (is_dir(name), is_dir(&format!("src/{name}"))) {
            (true, _) => name.to_string(),
            (false, true) => format!("src/{name}"),
            _ => format!("{{,src/}}{name}"),
        }
    };
    let (app, pages) = (place("app"), place("pages"));
    let extensions = strings(config.get("pageExtensions"));
    let mut inputs = vec![production("next-env.d.ts").within(dir)];
    for pattern in NEXT.production {
        let pattern = pattern.replace("{,src/}app/", &format!("{app}/"));
        let mut pattern = pattern.replace("{,src/}pages/", &format!("{pages}/"));
        let is_page = !pattern.contains("sitemap") && !pattern.contains("icon");
        if is_page && !extensions.is_empty() {
            let own = format!("{{{}}}", extensions.join(","));
            pattern = pattern.replace("{js,jsx,ts,tsx}", &own);
        }
        inputs.push(production(pattern).within(dir));
    }

    let null = &Value::Null;
    let turbopack = config.get("turbopack").unwrap_or(null);
    let mut loaders = Vec::new();
    for rule in values(turbopack.get("rules")) {
        find_loaders(rule, &mut loaders);
    }
    inputs.extend(loaders.into_iter().map(Input::module));
    let aliases = turbopack.get("resolveAlias").and_then(Value::as_object);
    for (name, target) in aliases.into_iter().flatten() {
        let target = target.get("browser").unwrap_or(target);
        let targets = strings(Some(target)).into_iter();
        let (local, others): (Vec<_>, Vec<_>) =
            targets.partition(|path| target.is_array() && is_internal(path));
        if !local.is_empty() {
            let local = local.into_iter().map(String::from).collect();
            inputs.push(Input::new(Kind::Alias(local), name).within(dir));
        }
        let is_pattern = |path: &&str| path.contains('*') && is_internal(path);
        let others = others.into_iter().filter(|path| !is_pattern(path));
        let others = others.filter(|path| !path.starts_with("@vercel/turbopack-next/"));
        inputs.extend(others.map(|path| Input::module(path).production().within(dir)));
    }
    let loader = config
        .get("images")
        .and_then(|images| text(images, "loaderFile"));
    let files = loader.into_iter().chain(text(config, "cacheHandler"));
    let files = files.chain(values(config.get("cacheHandlers")).filter_map(Value::as_str));
    inputs.extend(files.map(|path| super::file(path).production().within(dir)));
    inputs
}

fn find_loaders<'v>(rule: &'v Value, loaders: &mut Vec<&'v str>) {
    match rule {
        Value::Array(items) => items.iter().for_each(|item| find_loaders(item, loaders)),
        Value::Object(_) => {
            loaders.extend(text(rule, "loader"));
            if let Some(nested) = rule.get("loaders") {
                find_loaders(nested, loaders);
            }
        }
        rule => loaders.extend(rule.as_str()),
    }
}

const MDX_COMPONENTS: &str = "{src/,}mdx-components.{js,jsx,ts,tsx}";

/// See https://nextjs.org/docs/app/guides/mdx.
pub const NEXT_MDX: Plugin = Plugin {
    name: "next-mdx",
    enablers: &["@next/mdx"],
    config: &["next.config.{js,ts,cjs,mjs,mts}"],
    production: &[MDX_COMPONENTS],
    resolve_program: Some(|program, file| {
        let mut inputs = vec![production(MDX_COMPONENTS)];
        let found = ast::options_of(program, file, &["@next/mdx"]);
        for options in found.iter().filter_map(|argument| argument.get("options")) {
            let keys = ["remarkPlugins", "rehypePlugins", "recmaPlugins"].into_iter();
            let plugins = keys.flat_map(|key| names(options.get(key)));
            inputs.extend(plugins.map(module_or_package));
            let provider = text(options, "providerImportSource");
            let provider = provider.filter(|name| !is_internal(name));
            inputs.extend(provider.map(|name| Input::module(name).production()));
        }
        FromProgram::complete(inputs)
    }),
    ..super::PLUGIN
};

/// See https://nuxt.com/docs/api/nuxt-config.
pub const NUXT: Plugin = Plugin {
    name: "nuxt",
    enablers: &["nuxt", "nuxt-nightly"],
    config: &["nuxt.config.{js,cjs,mjs,ts,cts,mts}"],
    entry: NUXT_ENTRY,
    production: &[
        "app.{vue,jsx,tsx}",
        "error.{vue,jsx,tsx}",
        "router.options.ts",
        "{layouts,pages}/**/*.{vue,jsx,tsx}",
        "{middleware,plugins}/{*,*/index}.{js,mjs,cjs,jsx,ts,mts,cts,tsx}",
        NUXT_MODULES,
        "server/{api,middleware,plugins,routes,tasks}/**/*.ts",
    ],
    resolve_config: Some(resolve_nuxt),
    resolve: Some(|_| {
        let names = ["#components", "#imports", "#spa-template"].into_iter();
        let names = names.chain(["^#build/", "^#internal/"]);
        let ignored = names.map(|name| Input::new(Kind::Ignore("ignoreUnresolved"), name));
        ignored.collect()
    }),
    ..super::PLUGIN
};

const NUXT_ENTRY: &[&str] = &[
    "app.config.{js,mjs,cjs,jsx,ts,mts,cts,tsx}",
    "**/*.d.vue.ts",
];
const NUXT_MODULES: &str = "modules/**/*.{ts,vue}";

fn resolve_nuxt(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let dir = file.dir();
    let has_app = std::path::Path::new(&join(dir, "app")).is_dir();
    let default = if has_app { "app" } else { "." };
    let source = join(dir, text(config, "srcDir").unwrap_or(default));
    let server = join(dir, text(config, "serverDir").unwrap_or("server"));
    let expand = |path: &str| {
        let prefixes = [("~~/", dir), ("@@/", dir), ("~/", &source), ("@/", &source)];
        let mut prefixes = prefixes.into_iter();
        let path = prefixes.find_map(|(prefix, dir)| Some(join(dir, path.strip_prefix(prefix)?)));
        path
    };
    let expand = |path: &str| expand(path).unwrap_or_else(|| path.to_string());
    let mut inputs = Vec::new();

    for name in names(config.get("modules")) {
        inputs.push(module_or_package(&expand(name)).production());
    }
    for plugin in items(config.get("plugins")) {
        let path = plugin.as_str().or_else(|| text(plugin, "src"));
        inputs.extend(path.map(|path| Input::module(expand(path)).production()));
    }
    for handler in items(config.get("serverHandlers")) {
        inputs.extend(text(handler, "handler").map(|path| {
            let path = match path.strip_prefix("#server/") {
                Some(path) => join(&server, path),
                None => expand(path),
            };
            super::file(path).production()
        }));
    }
    let styles = strings(config.get("css")).into_iter();
    inputs.extend(styles.map(|path| match expand(path) {
        path if is_internal(&path) => super::file(path).production(),
        path => Input::module(path).production(),
    }));

    let own_dir = |name: &str| {
        let own = config.get("dir").and_then(|dirs| text(dirs, name));
        own.unwrap_or(name).to_string()
    };
    inputs.extend(
        NUXT_ENTRY
            .iter()
            .map(|path| Input::entry(*path).within(&source)),
    );
    let scripts = "{*,*/index}.{js,mjs,cjs,jsx,ts,mts,cts,tsx}";
    let patterns = [
        "app.{vue,jsx,tsx}".to_string(),
        "error.{vue,jsx,tsx}".to_string(),
        "router.options.ts".to_string(),
        format!("{}/**/*.{{vue,jsx,tsx}}", own_dir("layouts")),
        format!("{}/**/*.{{vue,jsx,tsx}}", own_dir("pages")),
        format!("{}/{scripts}", own_dir("middleware")),
        format!("{}/{scripts}", own_dir("plugins")),
        "components/global/**/*.{vue,jsx,tsx}".to_string(),
    ];
    inputs.extend(patterns.map(|pattern| production(pattern).within(&source)));
    let pattern = "{api,middleware,plugins,routes,tasks}/**/*.ts";
    inputs.push(production(pattern).within(&server));
    inputs.push(production(NUXT_MODULES).within(dir));

    let shared = join(dir, &own_dir("shared"));
    inputs.push(alias("#shared", &shared));
    inputs.push(alias("#shared/*", join(&shared, "*")));
    let aliases = config.get("alias").and_then(Value::as_object);
    for (name, path) in aliases.into_iter().flatten() {
        if let Some(path) = path.as_str().map(expand) {
            if path.ends_with('/') || std::path::Path::new(&join(dir, &path)).is_dir() {
                inputs.push(alias(join(name, "*"), join(&path, "*")).within(dir));
            }
            inputs.push(alias(name, path).within(dir));
        }
    }

    // A layer is a project of its own.
    let layers = config.get("extends");
    let source_of = |layer| -> Option<&str> {
        let layer: &Value = layer;
        let first = layer.as_str().or_else(|| layer.get(0)?.as_str());
        first.or_else(|| text(layer, "source"))
    };
    let layers = match layers {
        Some(Value::Array(layers)) => layers.as_slice(),
        Some(layer) => std::slice::from_ref(layer),
        None => &[],
    };
    for name in layers.iter().filter_map(source_of) {
        // Others are downloaded.
        if name.contains(':') {
            continue;
        }
        let path = expand(name);
        inputs.push(match is_internal(&path) {
            true => Input::config("nuxt", join(&join(dir, &path), "nuxt.config")).optional(true),
            false => Input::package(name).production(),
        });
    }
    let pattern = join("layers/*", NUXT.config[0]);
    let layers = file.project.glob(dir, &[pattern]).into_iter();
    inputs.extend(layers.map(|path| Input::config("nuxt", path)));
    inputs
}

const ROUTER_FILES: &str = "{js,jsx,ts,tsx,mjs,mts}";

/// See https://reactrouter.com/start/framework/routing.
pub const REACT_ROUTER: Plugin = Plugin {
    name: "react-router",
    enablers: &["@react-router/dev"],
    config: &[
        "react-router.config.{js,jsx,ts,tsx,mjs,mts}",
        "vite.config.{js,mjs,ts,cjs,mts,cts}",
    ],
    resolve_program: Some(|program, file| {
        if file.name().starts_with("vite.") {
            let configs = file.project.glob(
                file.dir(),
                &["react-router.config.{js,jsx,ts,tsx,mjs,mts}".to_string()],
            );
            if !configs.is_empty() {
                return FromProgram::complete(Vec::new());
            }
        }
        let dir = ast::collect_values(program, "appDirectory");
        let dir = join(file.dir(), dir.first().map_or("app", String::as_str));
        FromProgram::complete(resolve_react_router(&dir, file.project))
    }),
    ..super::PLUGIN
};

fn resolve_react_router(dir: &str, project: &Project) -> Vec<Input> {
    let mut inputs = vec![
        Input::entry(format!("routes.{ROUTER_FILES}")),
        production(format!("root.{ROUTER_FILES}")),
        production(format!("entry.{{client,server}}.{ROUTER_FILES}")),
    ];
    for path in project.glob(dir, &[format!("routes.{ROUTER_FILES}")]) {
        let source = std::fs::read_to_string(&path).unwrap_or_default();
        let found = scan::parse(&source, SourceType::ts(), |program| {
            ast::all_strings(program)
        });
        // Paths of files have an extension there.
        let found = found.unwrap_or_default().into_iter();
        let is_file = |path: &String| ROUTER_FILES.contains(extension(path).trim_matches('.'));
        let found = found.filter(|path| !extension(path).is_empty() && is_file(path));
        inputs.extend(found.map(|path| file(path).production()));
        if source.contains("flatRoutes") {
            inputs.push(production(format!("routes/**/*.{ROUTER_FILES}")));
        }
    }
    // It has a default for this file, which needs these.
    let entry = format!("entry.server.{ROUTER_FILES}");
    if project.glob(dir, &[entry]).is_empty() {
        let names = ["@react-router/node", "isbot"];
        inputs.extend(names.map(|name| Input::package(name).production()));
    }
    let is_file = |input: &Input| input.kind != Kind::Package;
    let inputs = inputs.into_iter().map(|input| match is_file(&input) {
        true => input.within(dir),
        false => input,
    });
    inputs.collect()
}

const ROUTE_TREE: &str = "src/routeTree.gen.{ts,js}";
const START_ENTRIES: &str = "src/{router,start,client,server}.{js,jsx,ts,tsx}";

/// See https://tanstack.com/router/latest/docs/api/file-based-routing.
pub const TANSTACK_ROUTER: Plugin = Plugin {
    name: "tanstack-router",
    enablers: &[
        "@tanstack/react-router",
        "@tanstack/solid-router",
        "@tanstack/vue-router",
        "@tanstack/svelte-router",
        "@tanstack/router-cli",
        "@tanstack/router-plugin",
        "@tanstack/react-start",
        "@tanstack/solid-start",
    ],
    config: &["tsr.config.json", "vite.config.{js,mjs,ts,cjs,mts,cts}"],
    production: &[ROUTE_TREE, START_ENTRIES],
    resolve_config: Some(|config, file| {
        let mut inputs = resolve_tanstack(text(config, "generatedRouteTree"), file.dir());
        let routes = text(config, "virtualRouteConfig");
        inputs.extend(routes.map(|path| super::file(join(file.dir(), path))));
        inputs
    }),
    needs_config: |file| file.name() == "tsr.config.json",
    resolve_program: Some(|program, file| {
        let modules = [
            "@tanstack/router-plugin/vite",
            "@tanstack/router-vite-plugin",
        ];
        let options = ast::options_of(program, file, &modules);
        let mut trees = options
            .iter()
            .filter_map(|options| text(options, "generatedRouteTree"));
        let root = ast::collect_values(program, "root");
        let dir = join(file.project.dir, root.first().map_or("", String::as_str));
        FromProgram::complete(resolve_tanstack(trees.next(), &dir))
    }),
    ..super::PLUGIN
};

fn resolve_tanstack(tree: Option<&str>, dir: &str) -> Vec<Input> {
    let tree = match tree {
        Some(path) => file(join(dir, path)).production(),
        None => production(ROUTE_TREE).within(dir),
    };
    vec![tree, production(START_ENTRIES).within(dir)]
}

/// See https://www.gatsbyjs.com/docs/reference/gatsby-project-structure/.
pub const GATSBY: Plugin = Plugin {
    name: "gatsby",
    enablers: &["gatsby", "gatsby-cli"],
    config: &[
        "gatsby-{config,node}.{js,mjs,jsx,ts,tsx}",
        "plugins/**/gatsby-node.{js,mjs,jsx,ts,tsx}",
    ],
    production: &[
        "gatsby-{browser,ssr}.{js,jsx,ts,tsx}",
        "src/api/**/*.{js,ts}",
        "src/{pages,templates}/**/*.{js,jsx,ts,tsx}",
        "src/html.{js,jsx,ts,tsx}",
        "plugins/**/gatsby-{browser,ssr}.{js,jsx,ts,tsx}",
    ],
    needs_config: |file| file.name().starts_with("gatsby-config"),
    resolve_config: Some(|config, _| {
        let mut plugins = Vec::new();
        find_gatsby_plugins(config, &mut plugins);
        plugins.into_iter().map(Input::module).collect()
    }),
    resolve_program: Some(|program, file| {
        let mut inputs: Vec<Input> = GATSBY
            .production
            .iter()
            .map(|path| production(*path))
            .collect();
        let plugins = ast::method_options(program, file, "setBabelPlugin");
        let plugins = plugins.iter().filter_map(|plugin| text(plugin, "name"));
        inputs.extend(plugins.map(Input::package));
        FromProgram {
            inputs,
            is_complete: false,
        }
    }),
    ..super::PLUGIN
};

fn find_gatsby_plugins<'v>(config: &'v Value, plugins: &mut Vec<&'v str>) {
    let nested = ["plugins", "gatsbyRemarkPlugins"].into_iter();
    for plugin in nested.flat_map(|key| items(config.get(key))) {
        plugins.extend(plugin.as_str().or_else(|| text(plugin, "resolve")));
        if let Some(options) = plugin.get("options") {
            find_gatsby_plugins(options, plugins);
        }
    }
}

/// See https://docusaurus.io/docs/configuration.
pub const DOCUSAURUS: Plugin = Plugin {
    name: "docusaurus",
    enablers: &["@docusaurus/core"],
    config: &["docusaurus.config.{js,cjs,mjs,ts,cts,mts}"],
    production: &[
        "src/{pages,theme}/**/*.{js,ts,jsx,tsx}",
        "{blog,docs}/**/*.mdx",
        "versioned_docs/**/*.{mdx,jsx,tsx}",
    ],
    resolve_config: Some(resolve_docusaurus),
    ..super::PLUGIN
};

fn resolve_docusaurus(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let dir = match file.name().starts_with("docusaurus.config.") {
        true => file.dir(),
        false => file.project.dir,
    };
    let mut inputs = vec![
        alias("@site/*", "./*").within(dir),
        Input::config("babel", "babel.config")
            .within(dir)
            .optional(true),
        Input::package("@docusaurus/module-type-aliases").optional(true),
        // These are parts of a theme, of the core, and what it generates.
        ignore("^(@theme|@theme-init|@theme-original)/.*"),
        ignore(DOCUSAURUS_CORE),
        ignore("^@generated/.*"),
    ];
    if config
        .pointer("/future/experimental_faster")
        .is_some_and(|value| *value != Value::Bool(false))
    {
        inputs.push(Input::package("@docusaurus/faster"));
    }
    inputs.extend(
        DOCUSAURUS
            .production
            .iter()
            .map(|path| production(*path).within(dir)),
    );

    for (key, kind) in [
        ("themes", "theme"),
        ("plugins", "plugin"),
        ("presets", "preset"),
    ] {
        for item in items(config.get(key)) {
            let options = item.get(1).unwrap_or(&Value::Null);
            let sidebar =
                text(options, "sidebarPath").or_else(|| text(options.get("docs")?, "sidebarPath"));
            inputs.extend(sidebar.map(|path| super::file(path).production().within(dir)));
            let Some(name) = item.as_str().or_else(|| item.get(0)?.as_str()) else {
                continue;
            };
            inputs.push(match is_internal(name) {
                true => super::file(join(file.dir(), name)).production(),
                false => {
                    let name = docusaurus_name(name, kind, file.project.manifest);
                    let input = Input::package(name);
                    if kind == "plugin" {
                        input
                    } else {
                        input.production()
                    }
                }
            });
        }
    }
    for item in ["scripts", "stylesheets"]
        .into_iter()
        .flat_map(|key| items(config.get(key)))
    {
        let path = item
            .as_str()
            .or_else(|| text(item, "src"))
            .or_else(|| text(item, "href"));
        let path = path.filter(|path| !path.contains("//"));
        inputs.extend(path.map(|path| {
            let path = join("static", path.trim_start_matches('/'));
            super::file(path).production().within(dir)
        }));
    }
    let modules = strings(config.get("clientModules")).into_iter();
    inputs.extend(modules.map(|path| super::file(join(dir, path)).production()));
    inputs
}

const DOCUSAURUS_CORE: &str = "^@docusaurus/(BrowserOnly|ComponentCreator|constants|ExecutionEnvironment|Head|Interpolate|isInternalUrl|Link|Noop|renderRoutes|router|Translate|useBaseUrl|useBrokenLinks|useDocusaurusContext|useGlobalData|useIsBrowser|useIsomorphicLayoutEffect|useRouteContext)$";

/// The package that a short name such as `classic` stands for.
fn docusaurus_name(name: &str, kind: &str, manifest: &Value) -> String {
    const OWN: &[&str] = &[
        "content-docs",
        "content-blog",
        "content-pages",
        "debug",
        "sitemap",
        "svgr",
        "rsdoctor",
        "pwa",
        "client-redirects",
        "ideal-image",
        "google-analytics",
        "google-gtag",
        "google-tag-manager",
        "classic",
        "live-codeblock",
        "search-algolia",
        "mermaid",
    ];
    let candidates = match name.strip_prefix('@').map(|rest| rest.split_once('/')) {
        None => vec![
            name.to_string(),
            format!("@docusaurus/{kind}-{name}"),
            format!("docusaurus-{kind}-{name}"),
        ],
        Some(None) => vec![format!("{name}/docusaurus-{kind}")],
        Some(Some((scope, rest))) => vec![
            name.to_string(),
            format!("@{scope}/docusaurus-{kind}-{rest}"),
        ],
    };
    let listed = candidates.iter().find(|name| lists(manifest, name));
    listed
        .cloned()
        .unwrap_or_else(|| match candidates.as_slice() {
            [name, ..] if name.contains(&format!("{kind}-")) => name.clone(),
            [_, own, other] => if OWN.contains(&name) { own } else { other }.clone(),
            names => names.last().cloned().unwrap_or_default(),
        })
}

/// See https://www.11ty.dev/docs/config/.
pub const ELEVENTY: Plugin = Plugin {
    name: "eleventy",
    enablers: &["@11ty/eleventy"],
    config: &[".eleventy.js", "eleventy.config.{js,cjs,mjs}"],
    production: &[
        "posts/**/*.11tydata.{js,cjs,mjs}",
        "_data/**/*.{js,cjs,mjs}",
    ],
    resolve_program: Some(|program, file| {
        let dir_set_by = |name: &str, key: &str, default: &str| {
            let set = ast::method_options(program, file, name);
            let set = set
                .iter()
                .find_map(|value| value.as_str().map(String::from));
            set.or_else(|| find_eleventy_dir(program, key))
                .unwrap_or_else(|| default.to_string())
        };
        let input = dir_set_by("setInputDirectory", "input", ".");
        let data = dir_set_by("setDataDirectory", "data", "_data");
        let mut formats = ast::collect_values(program, "templateFormats");
        if formats.is_empty() {
            formats.push("11ty.js".to_string());
        }
        let mut inputs = vec![
            production(join(&join(&input, &data), "**/*.{js,cjs,mjs}")),
            production(join(&input, &format!("**/*.{{{}}}", formats.join(",")))),
            production(join(&input, "**/*.11tydata.{js,cjs,mjs}")),
        ];
        for copied in ast::method_options(program, file, "addPassthroughCopy") {
            let paths = match &copied {
                Value::Object(map) => map.keys().map(String::as_str).collect(),
                path => strings(Some(path)),
            };
            for path in paths {
                let path = path.trim_start_matches("./");
                inputs.push(match path.strip_prefix("node_modules/") {
                    Some(name) => {
                        Input::package(package_name(name).unwrap_or_default()).production()
                    }
                    None if file.project.has(path) && !path.contains('.') => {
                        production(join(path, "**/*.{js,mjs,cjs,jsx,ts,tsx,mts,cts}"))
                    }
                    None => production(path),
                });
            }
        }
        FromProgram::complete(inputs)
    }),
    ..super::PLUGIN
};

/// The directory in `{ dir: { input: 'a' } }`.
fn find_eleventy_dir(program: &Program, key: &str) -> Option<String> {
    ast::collect_values(program, key).into_iter().next()
}

const ASTRO_ENTRY: &str = "src/{content/config,content.config}.{js,mjs,mts,ts}";

/// See https://docs.astro.build/en/reference/configuration-reference/.
pub const ASTRO: Plugin = Plugin {
    name: "astro",
    enablers: &["astro"],
    config: &["astro.config.{js,cjs,mjs,ts,mts}"],
    entry: &[ASTRO_ENTRY],
    production: &[
        "src/pages/**/*.{astro,mdx,js,ts}",
        "!src/pages/**/_*",
        "!src/pages/**/_*/**",
        "src/content/**/*.mdx",
        "src/{middleware,middleware/index,actions/index}.{js,ts}",
        "src/live.config.{js,mjs,mts,ts}",
    ],
    resolve_program: Some(|program, file| {
        let source = ast::collect_values(program, "srcDir").into_iter().next();
        let source = source.unwrap_or_else(|| "src".to_string());
        let place = |pattern: &str| match pattern.strip_prefix('!') {
            Some(pattern) => format!("!{}", join("", &pattern.replacen("src", &source, 1))),
            None => join("", &pattern.replacen("src", &source, 1)),
        };
        let mut inputs = vec![
            Input::entry(place(ASTRO_ENTRY)),
            // Its default for images.
            Input::package("sharp").optional(true),
        ];
        inputs.extend(ASTRO.production.iter().map(|path| production(place(path))));
        let services = ast::collect_values(program, "entrypoint").into_iter();
        let services = services.filter(|path| is_internal(path));
        inputs.extend(services.map(|path| super::file(path).production()));
        let found = ast::options_of(program, file, &["@lunariajs/starlight"]);
        let paths = found
            .iter()
            .filter_map(|options| text(options, "configPath"));
        inputs.extend(paths.map(|path| Input::config("lunaria", path)));
        FromProgram::complete(inputs)
    }),
    resolve: Some(|project| {
        let checks = |name: &str, args: &[crate::project::shell::Word]| {
            name == "astro" && args.iter().any(|arg| arg.value == "check")
        };
        let checks = !project.is_production && project.runs(&checks);
        let check = checks.then(|| Input::package("@astrojs/check"));
        check.into_iter().collect()
    }),
    ..super::PLUGIN
};

/// See https://github.com/delucis/astro-og-canvas.
pub const ASTRO_OG_CANVAS: Plugin = Plugin {
    name: "astro-og-canvas",
    enablers: &["astro-og-canvas"],
    resolve: Some(|_| vec![Input::package("canvaskit-wasm").production().optional(true)]),
    ..super::PLUGIN
};

/// See https://starlight.astro.build/reference/configuration/.
pub const STARLIGHT: Plugin = Plugin {
    name: "starlight",
    enablers: &["@astrojs/starlight"],
    config: ASTRO.config,
    resolve_program: Some(|program, file| {
        let mut inputs = Vec::new();
        for options in ast::options_of(program, file, &["@astrojs/starlight"]) {
            let mut used: Vec<&str> = values(options.get("components"))
                .filter_map(Value::as_str)
                .collect();
            used.extend(strings(options.get("customCss")));
            used.extend(strings(options.get("routeMiddleware")));
            inputs.extend(used.into_iter().map(|path| match is_internal(path) {
                true => production(path),
                false => Input::module(path).production(),
            }));
        }
        FromProgram::complete(inputs)
    }),
    ..super::PLUGIN
};

/// See https://lunaria.dev/reference/configuration/.
pub const LUNARIA: Plugin = Plugin {
    name: "lunaria",
    enablers: &["@lunariajs/core", "@lunariajs/starlight"],
    config: &["lunaria.config.json"],
    resolve_config: Some(|config, file| {
        let dir = file.dir();
        let files = items(config.get("files")).iter();
        let files = files
            .filter_map(|file| text(file, "location"))
            .map(production);
        let icon = config
            .pointer("/dashboard/favicon/inline")
            .and_then(Value::as_str);
        let used = strings(config.pointer("/dashboard/customCss")).into_iter();
        let used = used.chain(icon).chain(text(config, "renderer"));
        let used = used.map(|path| super::file(path).production());
        files.chain(used).map(|input| input.within(dir)).collect()
    }),
    ..super::PLUGIN
};

/// See https://svelte.dev/docs/kit/project-structure.
pub const SVELTEKIT: Plugin = Plugin {
    name: "sveltekit",
    enablers: &["@sveltejs/kit"],
    config: &["svelte.config.js", "vite.config.{js,mjs,ts,cjs,mts,cts}"],
    production: &[
        "src/routes/**/+{page,server,page.server,error,layout,layout.server}{,@*}.{js,ts,svelte}",
        "src/hooks{,.server,.client}.{js,ts}",
        "src/params/*.{js,ts}",
        "src/service-worker{,/index}.{js,ts}",
        "src/instrumentation.server.{js,ts}",
    ],
    resolve_program: Some(|program, _| {
        let library = ast::collect_values(program, "lib").into_iter().next();
        let library = library.unwrap_or_else(|| "src/lib".to_string());
        let mut inputs = vec![
            alias("$lib", &library),
            alias("$lib/*", join(&library, "*")),
        ];
        let provided = [r"^\$app/.+", r"^\$env/.+", r"^\$service-worker"];
        inputs.extend(provided.map(|name| Input::new(Kind::Ignore("ignoreUnresolved"), name)));
        inputs.extend(SVELTEKIT.production.iter().map(|path| production(*path)));
        FromProgram::complete(inputs)
    }),
    ..super::PLUGIN
};

/// See https://qwik.dev/docs/project-structure.
pub const QWIK: Plugin = Plugin {
    name: "qwik",
    enablers: &["@builder.io/qwik", "@qwik.dev/core"],
    entry: &["src/entry.dev.tsx"],
    production: &[
        "src/root.tsx",
        "src/entry.*.tsx",
        "src/routes/**/*.{tsx,ts,md,mdx}",
    ],
    resolve: Some(|_| {
        let provided = [
            "@qwik-city-plan",
            "@qwik-city-sw-register",
            "@qwik-client-manifest",
        ];
        let ignored = Kind::Ignore("ignoreDependencies");
        provided
            .map(|name| Input::new(ignored.clone(), name))
            .into()
    }),
    ..super::PLUGIN
};

/// See https://cli.vuejs.org/config/.
pub const VUE: Plugin = Plugin {
    name: "vue",
    enablers: &["vue"],
    config: &["vue.config.{js,cjs,mjs,ts}"],
    resolve: Some(|project| {
        let lints = |name: &str, args: &[crate::project::shell::Word]| {
            name == "vue-cli-service" && args.iter().any(|arg| arg.value == "lint")
        };
        let plugin = project.runs(&lints);
        let plugin = plugin.then(|| Input::package("@vue/cli-plugin-eslint"));
        plugin.into_iter().collect()
    }),
    ..super::PLUGIN
};

/// See https://quasar.dev/quasar-cli-vite/quasar-config-file.
pub const QUASAR: Plugin = Plugin {
    name: "quasar",
    enablers: &["@quasar/app", "@quasar/app-vite", "@quasar/app-webpack"],
    config: &["quasar.config.{js,cjs,mjs,ts}", "quasar.conf.js"],
    production: &[
        "src/App.vue",
        "src/{router,stores,store}/index.{js,ts}",
        "src-pwa/{register-service-worker,register-sw,custom-service-worker,sw/custom-sw}.{js,ts}",
        "src-electron/electron-{main,preload}.{js,ts}",
        "src-ssr/{server,middlewares/*}.{js,ts}",
        "src-bex/**/*.{js,ts}",
    ],
    resolve_config: Some(|config, file| {
        let dir = dirname(file.path);
        let mut inputs: Vec<Input> = QUASAR
            .production
            .iter()
            .map(|path| production(*path))
            .collect();
        let own = values(config.get("sourceFiles")).filter_map(Value::as_str);
        inputs.extend(own.map(|path| super::file(path).production()));
        for (key, place) in [("boot", "src/boot"), ("css", "src/css")] {
            for item in items(config.get(key)) {
                let path = item.as_str().or_else(|| text(item, "path"));
                inputs.extend(path.map(|path| match path.strip_prefix('~') {
                    Some(name) => {
                        Input::package(package_name(name).unwrap_or_default()).production()
                    }
                    None => super::file(join(place, path)).production(),
                }));
            }
        }
        if !items(config.get("extras")).is_empty() {
            inputs.push(Input::package("@quasar/extras").production());
        }
        inputs.into_iter().map(|input| input.within(dir)).collect()
    }),
    ..super::PLUGIN
};

/// See https://cli.emberjs.com/release/basic-use/folder-layout/.
pub const EMBER: Plugin = Plugin {
        name: "ember",
    enablers: &["ember-cli", "ember-source"],
    is_enabled: Some(|project| lists(project.manifest, "ember-source")),
        entry: &["{ember-cli-build,testem}.{js,cjs,mjs}", "config/*.js", "blueprints/*/index.js", "server/index.js", "server/{mocks,proxies}/**/*.js", "tests/test-helper.{js,ts}", "tests/**/*{-,.}test.{js,ts,gjs,gts}", "tests/dummy/config/*.js", "tests/dummy/app/styles/app.{css,scss,sass,less,styl}", "tests/dummy/app/{app,router,resolver}.{js,ts}", "tests/dummy/app/{adapters,components,controllers,helpers,initializers,instance-initializers,locations,models,modifiers,routes,serializers,services,templates,transforms}/**/*.{js,ts,gjs,gts}", "addon-test-support/**/*.{js,ts,gjs,gts}"],
        production: &["app/styles/app.{css,scss,sass,less,styl}", "app/{app,router,resolver}.{js,ts}", "app/{adapters,components,controllers,helpers,initializers,instance-initializers,locations,models,modifiers,routes,serializers,services,templates,transforms}/**/*.{js,ts,gjs,gts}", "addon/**/*.{js,ts,gjs,gts}"],
        project: &["!blueprints/*/files/**"],
    resolve: Some(|project| {
        // It loads all addons by itself.
        let addons = project.installed_for("ember", |manifest| {
            strings(manifest.get("keywords")).contains(&"ember-addon")
        });
        let development = project.manifest.get("devDependencies");
        let addons = addons.into_iter().map(|name| Input {
            is_production: development.is_none_or(|names| names.get(&name).is_none()),
            ..Input::package(name)
        });
        let mut inputs: Vec<Input> = addons.collect();
        if lists(project.manifest, "ember-auto-import") {
            inputs.push(Input::package("webpack").production().optional(true));
        }
        // Code imports files of the app by its name.
        let name = text(project.manifest, "name");
        if let Some(name) = name.filter(|_| project.manifest.get("exports").is_none()) {
            inputs.push(alias(format!("{name}/tests/*"), "./tests/*"));
            inputs.push(alias(format!("{name}/*"), "./app/*"));
        }
        inputs
    }),
    ..super::PLUGIN
};
