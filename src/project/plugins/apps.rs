//! Frameworks for mobile and desktop apps.

use std::path::Path;

use serde_json::Value;

use super::{
    ast, file, is_internal, items, names, text, values, ConfigFile, FromProgram, Input, Plugin,
};
use crate::{project::path::join, value::strings};

fn production(name: &str) -> Input {
    Input::package(name).production()
}

const EXPO_CONFIG: &[&str] = &["app.json", "app.config.{json,ts,js,mts,cts,mjs,cjs}"];

/// See https://docs.expo.dev/versions/latest/config/app/.
pub const EXPO: Plugin = Plugin {
    name: "expo",
    enablers: &["expo"],
    config: EXPO_CONFIG,
    resolve_config: Some(resolve_expo),
    resolve: Some(|_| {
        let ignored = super::Kind::Ignore("ignoreUnresolved");
        vec![
            // Metro and `expo lint` use them by themselves.
            Input::package("@babel/core").optional(true),
            Input::package("eslint").optional(true),
            Input::package("eslint-config-expo").optional(true),
            Input::config("babel", "babel.config").optional(true),
            Input::new(ignored, "babel-preset-expo"),
        ]
    }),
    ..super::PLUGIN
};

fn resolve_expo(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let config = config.get("expo").unwrap_or(config);
    let plugins = names(config.get("plugins")).into_iter();
    let mut inputs: Vec<Input> = plugins
        .map(|name| match is_internal(name) {
            true => super::file(name),
            false => Input::package(crate::package::package_name(name).unwrap_or_default()),
        })
        .collect();
    let optional =
        ["expo-atlas", "expo-dev-client"].map(|name| Input::package(name).optional(true));
    inputs.extend(optional);
    inputs.push(production("expo-insights").optional(true));

    let updates = config.get("updates").unwrap_or(&Value::Null);
    let is_enabled = updates.get("enabled").and_then(Value::as_bool);
    if is_enabled != Some(false) {
        let is_needed = is_enabled == Some(true) || text(updates, "url").is_some();
        inputs.push(production("expo-updates").optional(!is_needed));
    }
    let has = |path: &str| config.pointer(path).is_some_and(|value| !value.is_null());
    if has("/notification") {
        inputs.push(production("expo-notifications"));
    }
    let uses_router = text(file.project.manifest, "main") == Some("expo-router/entry");
    if uses_router {
        inputs.push(production("expo-router"));
    }
    let platforms = match config.get("platforms") {
        Some(platforms) => strings(Some(platforms)),
        None => vec!["ios", "android"],
    };
    if platforms.contains(&"web") {
        inputs.extend(["react-native-web", "react-dom"].map(production));
        if !uses_router && !file.project.has_plugin("expo-router") {
            inputs.push(Input::package("@expo/metro-runtime"));
        }
    }
    let (android, ios) = (platforms.contains(&"android"), platforms.contains(&"ios"));
    let has_style = has("/userInterfaceStyle") || has("/android/userInterfaceStyle");
    let has_color = has("/backgroundColor") || has("/ios/backgroundColor");
    if android && has_style || ios && has_color {
        inputs.push(production("expo-system-ui"));
    }
    if android && has("/androidNavigationBar") {
        inputs.push(production("expo-navigation-bar"));
    }
    inputs
}

/// See https://docs.expo.dev/router/reference/src-directory/.
pub const EXPO_ROUTER: Plugin = Plugin {
    name: "expo-router",
    enablers: &["expo-router"],
    config: EXPO_CONFIG,
    production: &["{,src/}app/**/*.{js,jsx,ts,tsx}"],
    resolve_config: Some(|config, _| {
        let config = config.get("expo").unwrap_or(config);
        let mut plugins = items(config.get("plugins")).iter();
        let options =
            plugins.find(|plugin| plugin.get(0).is_some_and(|name| name == "expo-router"));
        let root = options.and_then(|plugin| text(plugin.get(1)?, "root"));
        let pattern = match root {
            Some(root) => join(root, "**/*.{js,jsx,ts,tsx}"),
            None => EXPO_ROUTER.production[0].to_string(),
        };
        vec![Input::entry(pattern).production()]
    }),
    ..super::PLUGIN
};

/// See https://metrobundler.dev/docs/configuration.
pub const METRO: Plugin = Plugin {
    name: "metro",
    enablers: &["metro", "@react-native/metro-config", "expo"],
    config: &[
        "metro.config.{js,cjs,mjs,ts,cts,mts,json}",
        ".config/metro.{js,cjs,mjs,ts,cts,mts,json}",
        "package.json",
    ],
    production: &["src/**/*.{ios,android,windows,web,native,default}.{js,jsx,json,ts,tsx}"],
    resolve_config: Some(|config, _| {
        let null = &Value::Null;
        let resolver = config.get("resolver").unwrap_or(null);
        let platforms = ["ios", "android", "windows", "web", "native", "default"].into_iter();
        let platforms: Vec<_> = platforms
            .chain(strings(resolver.get("platforms")))
            .collect();
        let mut extensions = strings(resolver.get("sourceExts"));
        // The rest of the list is often not constant, as in `[...defaults, 'svg']`.
        extensions.extend(["js", "jsx", "json", "ts", "tsx"]);
        let pattern = format!(
            "src/**/*.{{{}}}.{{{}}}",
            platforms.join(","),
            extensions.join(",")
        );
        let root = text(config, "projectRoot");
        let mut entries = vec![join(root.unwrap_or_default(), &pattern)];
        entries.extend(root.map(|root| join(root, "index.{js,jsx,ts,tsx}")));
        let entries = entries
            .into_iter()
            .map(|path| Input::entry(path).production());

        let transformer = config.get("transformer").unwrap_or(null);
        let mut modules = strings(transformer.get("assetPlugins"));
        modules.extend(text(config, "transformerPath"));
        modules.extend(text(transformer, "minifierPath"));
        modules.extend(text(transformer, "babelTransformerPath"));
        let modules = modules.into_iter().map(|name| {
            let is_default = matches!(name, "metro-transform-worker" | "metro-minify-terser");
            Input::module(name).optional(is_default)
        });
        entries.chain(modules).collect()
    }),
    ..super::PLUGIN
};

/// See https://github.com/react-native-community/cli/blob/main/docs/configuration.md.
pub const REACT_NATIVE: Plugin = Plugin {
    name: "react-native",
    enablers: &["react-native"],
    config: &["react-native.config.{js,cjs,mjs,ts}"],
    resolve_config: Some(|config, _| {
        let dependencies = config.get("dependencies").and_then(Value::as_object);
        let dependencies = dependencies.into_iter().flat_map(|map| map.keys());
        let platforms = values(config.get("platforms"));
        let platforms = platforms.filter_map(|platform| text(platform, "npmPackageName"));
        let dependencies = dependencies.map(Input::package);
        dependencies.chain(platforms.map(production)).collect()
    }),
    resolve: Some(|_| {
        let names = [
            "@react-native-community/cli",
            "@react-native-community/cli-platform-android",
            "@react-native-community/cli-platform-ios",
        ];
        names.map(|name| Input::package(name).optional(true)).into()
    }),
    ..super::PLUGIN
};

/// See https://capacitorjs.com/docs/config.
pub const CAPACITOR: Plugin =
    Plugin {
        name: "capacitor",
        enablers: &["@capacitor/*"],
        config: &["capacitor.config.{json,js,ts}"],
        resolve_config: Some(|config, file| {
            let is_there = |platform: &str, default: &str, markers: &[&str]| {
                let dir = config
                    .get(platform)
                    .and_then(|options| text(options, "path"));
                let dir = join(file.dir(), dir.unwrap_or(default));
                markers
                    .iter()
                    .any(|name| Path::new(&join(&dir, name)).is_file())
            };
            let mut platforms = Vec::new();
            if is_there("android", "android", &["capacitor.settings.gradle"]) {
                platforms.push("android");
            }
            if is_there(
                "ios",
                "ios",
                &["App/Podfile", "App/CapApp-SPM/Package.swift"],
            ) {
                platforms.push("ios");
            }
            let included = config.get("includePlugins");
            let mut used: Vec<String> = Vec::new();
            if platforms.is_empty() {
                used.extend(strings(included).into_iter().map(String::from));
            }
            for platform in platforms {
                used.push(format!("@capacitor/{platform}"));
                let own = config
                    .get(platform)
                    .and_then(|options| options.get("includePlugins"));
                match own.or(included) {
                    Some(names) => used.extend(strings(Some(names)).into_iter().map(String::from)),
                    None => {
                        let path = format!("/capacitor/{platform}");
                        used.extend(file.project.installed_for("capacitor", |manifest| {
                            manifest.pointer(&path).is_some()
                        }));
                    }
                }
            }
            used.iter().map(|name| production(name)).collect()
        }),
        ..super::PLUGIN
    };

/// See https://tauri.app/reference/config/.
pub const TAURI: Plugin = Plugin {
    name: "tauri",
    enablers: &["@tauri-apps/cli"],
    config: &[
        "{,src-tauri/}tauri.conf.{json,json5}",
        "src-tauri/tauri.{macos,linux,windows,android,ios}.conf.{json,json5}",
        "src-tauri/Tauri{,.macos,.linux,.windows,.android,.ios}.toml",
    ],
    resolve_config: Some(|config, file| {
        let build = config.get("build").unwrap_or(&Value::Null);
        let keys = [
            ["beforeDevCommand", "before-dev-command"],
            ["beforeBuildCommand", "before-build-command"],
            ["beforeBundleCommand", "before-bundle-command"],
        ];
        let mut inputs = Vec::new();
        for command in keys.iter().filter_map(|keys| {
            let mut keys = keys.iter();
            keys.find_map(|key| build.get(key))
        }) {
            let script = command.as_str().or_else(|| text(command, "script"));
            let dir = match text(command, "cwd") {
                Some(dir) => join(file.dir(), dir),
                None => file.project.dir.to_string(),
            };
            inputs.extend(file.optional_commands_in(&dir, script));
        }
        inputs
    }),
    ..super::PLUGIN
};

/// See https://www.electron.build/configuration.
pub const ELECTRON_BUILDER: Plugin = Plugin {
    name: "electron-builder",
    enablers: &["electron-builder"],
    config: &[
        "package.json",
        "electron-builder.{yml,yaml,json,json5,toml,js,cjs,ts}",
    ],
    manifest_key: Some("build"),
    resolve_config: Some(|config, file| {
        const PATHS: &[&str] = &[
            "/beforePack",
            "/afterExtract",
            "/afterPack",
            "/afterSign",
            "/artifactBuildStarted",
            "/artifactBuildCompleted",
            "/afterAllArtifactBuild",
            "/msiProjectCreated",
            "/appxManifestCreated",
            "/onNodeModuleFile",
            "/beforeBuild",
            "/mac/sign",
            "/mas/sign",
            "/masDev/sign",
            "/win/signtoolOptions/sign",
        ];
        let hooks = PATHS
            .iter()
            .filter_map(|path| config.pointer(path)?.as_str());
        let hooks = hooks.map(|path| Input::module(path).within(file.project.dir));
        hooks.collect()
    }),
    ..super::PLUGIN
};

/// See https://www.electronforge.io/config/configuration.
pub const ELECTRON_FORGE: Plugin = Plugin {
    name: "electron-forge",
    enablers: &["@electron-forge/cli"],
    config: &["package.json", "forge.config.{js,mjs,cjs,ts,mts,cts}"],
    manifest_key: Some("config.forge"),
    // In `new VitePlugin({ ... })`, for example.
    resolve_program: Some(|program, file| {
        let mut inputs = Vec::new();
        for name in ["entry", "js"] {
            let paths = ast::collect_values(program, name).into_iter();
            let paths = paths.map(|path| super::file(path).production().within(file.project.dir));
            inputs.extend(paths);
        }
        let configs = ast::collect_values(program, "config").into_iter();
        inputs.extend(configs.map(|path| {
            let is_vite = path.contains("vite");
            let bundler = if is_vite { "vite" } else { "webpack" };
            Input::config(bundler, path).within(file.project.dir)
        }));
        FromProgram {
            inputs,
            is_complete: false,
        }
    }),
    resolve_config: Some(|config, file| {
        if let Some(path) = config.as_str() {
            return vec![Input::config("electron-forge", path)];
        }
        let lists = ["makers", "publishers", "plugins"].into_iter();
        let mut inputs = Vec::new();
        for item in lists.flat_map(|key| items(config.get(key))) {
            let name = text(item, "name").unwrap_or_default();
            if name.contains('/') || !name.is_empty() && !matches!(name, "vite" | "webpack") {
                inputs.push(Input::package(name));
            }
            if let Some(options) = item.get("config") {
                inputs.extend(find_forge_files(name, options, file.project.dir));
            }
        }
        inputs
    }),
    ..super::PLUGIN
};

/// The files to bundle, and the configuration for that.
fn find_forge_files(name: &str, options: &Value, dir: &str) -> Vec<Input> {
    let mut inputs = Vec::new();
    let mut add = |value: Option<&Value>| {
        let mut paths = strings(value);
        paths.extend(values(value).filter_map(Value::as_str));
        let paths = paths.into_iter();
        inputs.extend(paths.map(|path| file(path).production().within(dir)));
    };
    let list = |value: Option<&'_ Value>| match value {
        Some(Value::Array(items)) => items.clone(),
        value => value.cloned().into_iter().collect::<Vec<_>>(),
    };
    let mut configs = Vec::new();
    let bundler = match name {
        "vite" | "@electron-forge/plugin-vite" => "vite",
        "webpack" | "@electron-forge/plugin-webpack" => "webpack",
        _ => return Vec::new(),
    };
    configs.extend(options.get("mainConfig").cloned());
    for build in list(options.get("build")) {
        add(build.get("entry"));
        configs.extend(build.get("config").cloned());
    }
    for renderer in list(options.get("renderer")) {
        configs.extend(renderer.get("config").cloned());
        for entry in items(renderer.get("entryPoints")) {
            add(entry.get("js"));
            add(entry.pointer("/preload/js"));
            configs.extend(entry.pointer("/preload/config").cloned());
        }
    }
    let configs = configs.iter().filter_map(Value::as_str);
    inputs.extend(configs.map(|path| Input::config(bundler, path).within(dir)));
    inputs
}
