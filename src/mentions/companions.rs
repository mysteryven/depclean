//! Packages that others need without anything naming them. Installed packages
//! say so in their peer dependencies, and so do most lockfiles. This is for the rest.

use serde_json::{Map, Value};

const COMPANIONS: &[(&str, &[&str])] = &[
    (
        "@angular-devkit/build-angular",
        &["@angular/compiler", "@angular/compiler-cli"],
    ),
    (
        "@angular/build",
        &["@angular/compiler", "@angular/compiler-cli"],
    ),
    (
        "@angular/core",
        &["@angular/compiler", "rxjs", "tslib", "zone.js"],
    ),
    ("@apollo/client", &["graphql"]),
    ("@babel/cli", &["@babel/core"]),
    ("@babel/plugin-transform-runtime", &["@babel/runtime"]),
    ("@babel/preset-env", &["@babel/core"]),
    ("@babel/preset-flow", &["@babel/core"]),
    ("@babel/preset-react", &["@babel/core"]),
    ("@babel/preset-typescript", &["@babel/core"]),
    ("@cloudflare/vite-plugin", &["wrangler"]),
    ("@docusaurus/core", &["@mdx-js/react", "react", "react-dom"]),
    ("@glint/environment-ember-loose", &["@glint/core"]),
    ("@mui/material", &["@emotion/react", "@emotion/styled"]),
    ("@nestjs/core", &["reflect-metadata", "rxjs"]),
    ("@nestjs/passport", &["passport"]),
    ("@pandacss/dev", &["postcss"]),
    (
        "@react-navigation/bottom-tabs",
        &["react-native-safe-area-context", "react-native-screens"],
    ),
    (
        "@react-navigation/drawer",
        &[
            "react-native-gesture-handler",
            "react-native-reanimated",
            "react-native-safe-area-context",
            "react-native-screens",
        ],
    ),
    (
        "@react-navigation/native-stack",
        &["react-native-safe-area-context", "react-native-screens"],
    ),
    (
        "@react-navigation/stack",
        &[
            "@react-native-community/masked-view",
            "react-native-gesture-handler",
            "react-native-safe-area-context",
            "react-native-screens",
        ],
    ),
    ("@react-router/dev", &["@react-router/node", "isbot"]),
    ("@remix-run/dev", &["@remix-run/node", "isbot"]),
    (
        "@sveltejs/kit",
        &["@sveltejs/vite-plugin-svelte", "svelte", "typescript"],
    ),
    ("@swc/core", &["@swc/helpers"]),
    ("@tailwindcss/postcss", &["postcss"]),
    ("@tailwindcss/vite", &["tailwindcss"]),
    ("@trpc/client", &["@trpc/server"]),
    ("@vitejs/plugin-legacy", &["terser"]),
    ("astro", &["@astrojs/check", "sharp"]),
    ("autoprefixer", &["postcss"]),
    ("babel-jest", &["@babel/core"]),
    ("babel-loader", &["@babel/core", "webpack"]),
    ("electron-vite", &["vite"]),
    ("ember-auto-import", &["webpack"]),
    (
        "ember-cli",
        &["broccoli-asset-rev", "ember-source", "loader.js"],
    ),
    ("enzyme-adapter-react-16", &["react", "react-dom"]),
    (
        "eslint-plugin-prettier",
        &["eslint-config-prettier", "prettier"],
    ),
    ("expo", &["@expo/webpack-config"]),
    (
        "expo-router",
        &[
            "expo-constants",
            "expo-linking",
            "react-dom",
            "react-native-safe-area-context",
            "react-native-screens",
            "react-native-web",
        ],
    ),
    ("gatsby", &["react", "react-dom"]),
    ("jest-environment-jsdom", &["jsdom"]),
    ("karma-coverage", &["karma"]),
    ("karma-jasmine", &["jasmine-core"]),
    ("metro-react-native-babel-preset", &["@babel/core"]),
    ("next", &["react", "react-dom", "sharp"]),
    ("nitro", &["rolldown"]),
    ("nuxt", &["vue", "vue-router"]),
    ("oxlint", &["oxlint-tsgolint"]),
    ("react-dom", &["react"]),
    (
        "react-native",
        &["@babel/runtime", "@react-native-community/cli", "react"],
    ),
    ("react-native-reanimated", &["react-native-worklets"]),
    ("remotion", &["react", "react-dom"]),
    ("rspress", &["react", "react-dom"]),
    ("serverless-esbuild", &["esbuild"]),
    ("tailwindcss", &["postcss"]),
    ("ts-jest", &["typescript"]),
    ("ts-loader", &["typescript"]),
    ("ts-node", &["typescript"]),
    ("tsdown", &["unrun"]),
    // Version 7, next to an older one for its API
    ("typescript", &["@typescript/native"]),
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
