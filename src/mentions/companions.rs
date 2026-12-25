//! Packages that others need without anything naming them. Installed packages
//! say so in their peer dependencies. This is for projects that aren't installed.

use serde_json::{Map, Value};

const COMPANIONS: &[(&str, &[&str])] = &[
    ("@babel/plugin-transform-runtime", &["@babel/runtime"]),
    ("@cloudflare/vite-plugin", &["wrangler"]),
    ("@docusaurus/core", &["@mdx-js/react", "react", "react-dom"]),
    ("@pandacss/dev", &["postcss"]),
    ("@react-router/dev", &["@react-router/node", "isbot"]),
    ("@remix-run/dev", &["@remix-run/node", "isbot"]),
    (
        "@sveltejs/kit",
        &["@sveltejs/vite-plugin-svelte", "svelte", "typescript"],
    ),
    ("@swc/core", &["@swc/helpers"]),
    ("@tailwindcss/postcss", &["postcss"]),
    ("@tailwindcss/vite", &["tailwindcss"]),
    ("@vitejs/plugin-legacy", &["terser"]),
    ("astro", &["@astrojs/check", "sharp"]),
    ("autoprefixer", &["postcss"]),
    ("ember-cli", &["ember-source"]),
    ("expo-router", &["react-dom", "react-native-web"]),
    ("gatsby", &["react", "react-dom"]),
    ("jest-environment-jsdom", &["jsdom"]),
    ("karma-coverage", &["karma"]),
    ("karma-jasmine", &["jasmine-core"]),
    ("next", &["react", "react-dom"]),
    ("nitro", &["rolldown"]),
    ("nuxt", &["vue", "vue-router"]),
    ("oxlint", &["oxlint-tsgolint"]),
    ("react-dom", &["react"]),
    ("react-native", &["@react-native-community/cli", "react"]),
    ("rspress", &["react", "react-dom"]),
    ("serverless-esbuild", &["esbuild"]),
    ("tailwindcss", &["postcss"]),
    ("ts-jest", &["typescript"]),
    ("ts-loader", &["typescript"]),
    ("ts-node", &["typescript"]),
    ("tsdown", &["unrun"]),
    ("webpack-cli", &["webpack"]),
    ("webpack-dev-server", &["webpack"]),
];

pub fn companions_of(package: &str) -> &'static [&'static str] {
    let mut companions = COMPANIONS.iter();
    let found = companions.find(|(name, _)| *name == package);
    found.map_or(&[], |(_, companions)| companions)
}

/// Declared companions of used packages are used in the same files.
pub fn add_companions(using: &mut Map<String, Value>, deps: &[String]) {
    for (package, companions) in COMPANIONS {
        let Some(files) = using.get(*package).cloned() else {
            continue;
        };
        for companion in *companions {
            let is_declared = deps.iter().any(|dep| dep == companion);
            if is_declared && !using.contains_key(*companion) {
                using.insert(companion.to_string(), files.clone());
            }
        }
    }
}
