//! Projects of common kinds. Each one says exactly which packages are unused, so
//! this fails for a package that is wrongly reported, and for one that is missed.

use std::{collections::BTreeSet, env, fs, path::Path, process};

struct Project {
    name: &'static str,
    /// Something uses these.
    used: &'static [&'static str],
    /// Nothing does.
    unused: &'static [&'static str],
    scripts: &'static str,
    files: &'static [(&'static str, &'static str)],
}

const PROJECTS: &[Project] = &[
    Project {
        name: "vite",
        used: &["react", "react-dom", "vite", "@vitejs/plugin-react", "typescript", "vitest", "jsdom"],
        unused: &["lodash", "@vitejs/plugin-vue", "happy-dom", "sass"],
        scripts: r#""dev": "vite", "build": "tsc && vite build", "test": "vitest""#,
        files: &[
            ("index.html", r#"<script type="module" src="/src/main.tsx"></script>"#),
            ("src/main.tsx", "import { createRoot } from 'react-dom/client'; import App from './App'; createRoot(document.body).render(<App />);"),
            ("src/App.tsx", "import { useState } from 'react'; export default () => useState(0);"),
            ("vite.config.ts", "import react from '@vitejs/plugin-react'; export default { plugins: [react()], test: { environment: 'jsdom' } };"),
        ],
    },
    Project {
        name: "next",
        used: &["next", "react", "react-dom", "tailwindcss", "@tailwindcss/postcss", "eslint", "eslint-config-next"],
        unused: &["axios", "autoprefixer", "eslint-plugin-vue", "swr"],
        scripts: r#""dev": "next dev", "lint": "eslint .""#,
        files: &[
            ("app/page.tsx", "import Link from 'next/link'; export default () => <Link href='/' />;"),
            ("app/globals.css", "@import 'tailwindcss';"),
            ("app/layout.tsx", "import './globals.css'; export default ({ children }) => children;"),
            ("postcss.config.mjs", "export default { plugins: ['@tailwindcss/postcss'] };"),
            ("eslint.config.mjs", "import next from 'eslint-config-next'; export default [...next];"),
        ],
    },
    Project {
        name: "nest",
        used: &["@nestjs/core", "@nestjs/common", "@nestjs/cli", "reflect-metadata", "rxjs", "jest", "ts-jest"],
        unused: &["@nestjs/swagger", "class-validator", "supertest"],
        scripts: r#""start": "nest start", "test": "jest""#,
        files: &[
            ("src/main.ts", "import { NestFactory } from '@nestjs/core'; import { AppModule } from './app.module'; NestFactory.create(AppModule);"),
            ("src/app.module.ts", "import { Module } from '@nestjs/common'; @Module({}) export class AppModule {}"),
            ("jest.config.js", "module.exports = { transform: { '^.+\\\\.ts$': 'ts-jest' } };"),
        ],
    },
    Project {
        name: "express",
        used: &["express", "dotenv", "nodemon", "mocha", "chai"],
        unused: &["body-parser", "cors", "sinon"],
        scripts: r#""start": "node -r dotenv/config server.js", "dev": "nodemon server.js", "test": "mocha""#,
        files: &[
            ("server.js", "const express = require('express'); express().listen(1);"),
            ("test/server.js", "const { expect } = require('chai'); expect(1);"),
        ],
    },
    Project {
        name: "library",
        used: &["tsup", "typescript", "tslib", "husky", "lint-staged", "prettier", "@changesets/cli"],
        unused: &["rollup", "rimraf", "is-odd"],
        scripts: r#""build": "tsup src/index.ts", "prepare": "husky", "release": "changeset publish""#,
        files: &[
            ("src/index.ts", "import { __assign } from 'tslib'; export { __assign };"),
            ("tsconfig.json", r#"{ "compilerOptions": { "importHelpers": true } }"#),
            (".husky/pre-commit", "npx lint-staged"),
            (".lintstagedrc.json", r#"{ "*.ts": "prettier --write" }"#),
            (".changeset/config.json", "{}"),
        ],
    },
    Project {
        name: "webpack",
        used: &["webpack", "webpack-cli", "babel-loader", "@babel/core", "@babel/preset-env", "css-loader", "style-loader"],
        unused: &["file-loader", "@babel/preset-react", "html-webpack-plugin"],
        scripts: r#""build": "webpack""#,
        files: &[
            ("src/index.js", "import './style.css';"),
            ("src/style.css", "a {}"),
            ("webpack.config.js", "module.exports = { module: { rules: [{ test: /js$/, use: 'babel-loader' }, { test: /css$/, use: ['style-loader', 'css-loader'] }] } };"),
            (".babelrc", r#"{ "presets": ["@babel/env"] }"#),
        ],
    },
    Project {
        name: "types",
        used: &["express", "@types/express", "@types/node", "typescript"],
        unused: &["@types/lodash", "@types/react"],
        scripts: r#""build": "tsc""#,
        files: &[("index.ts", "import type { Request } from 'express'; import fs from 'node:fs'; export default (a: Request) => fs;")],
    },
    Project {
        name: "expo",
        used: &["expo", "expo-router", "react", "react-native", "expo-camera", "babel-preset-expo", "@babel/core", "jest-expo", "jest"],
        unused: &["expo-av", "react-native-svg", "moment"],
        scripts: r#""start": "expo start", "test": "jest""#,
        files: &[
            ("app/index.tsx", "import { Text } from 'react-native'; export default () => <Text />;"),
            ("app.json", r#"{ "expo": { "plugins": ["expo-router", ["expo-camera", {}]] } }"#),
            ("babel.config.js", "module.exports = (api) => ({ presets: ['babel-preset-expo'] });"),
            ("jest.config.js", "module.exports = { preset: 'jest-expo' };"),
        ],
    },
    Project {
        name: "electron",
        used: &["electron", "electron-builder", "electron-updater", "concurrently", "wait-on", "cross-env"],
        unused: &["electron-store", "electron-devtools-installer", "npm-run-all"],
        scripts: r#""dev": "concurrently \"vite\" \"wait-on http://localhost:1 && cross-env A=1 electron .\"", "pack": "electron-builder""#,
        files: &[
            ("index.js", "const { app } = require('electron'); const { autoUpdater } = require('electron-updater'); app.on('ready', () => autoUpdater.checkForUpdates());"),
            ("electron-builder.yml", "appId: a"),
        ],
    },
    Project {
        name: "angular",
        used: &["@angular/core", "@angular/platform-browser", "@angular/cli", "@angular/build", "@angular/compiler-cli", "typescript", "sass", "karma", "karma-jasmine"],
        unused: &["@angular/animations", "karma-coverage", "less"],
        scripts: r#""start": "ng serve", "test": "ng test""#,
        files: &[
            ("angular.json", r#"{ "projects": { "a": { "architect": {
                "build": { "builder": "@angular/build:application", "options": { "browser": "src/main.ts", "tsConfig": "tsconfig.json", "styles": ["src/styles.scss"] } },
                "test": { "builder": "@angular/build:karma", "options": { "karmaConfig": "karma.conf.js" } } } } } }"#),
            ("tsconfig.json", "{}"),
            ("src/main.ts", "import { bootstrapApplication } from '@angular/platform-browser'; import { Component } from '@angular/core'; @Component({}) class A {} bootstrapApplication(A);"),
            ("src/styles.scss", "a {}"),
            ("karma.conf.js", "module.exports = (config) => config.set({ plugins: [require('karma-jasmine')] });"),
        ],
    },
    Project {
        name: "storybook",
        used: &["react", "storybook", "@storybook/react-vite", "@storybook/addon-docs", "vite"],
        unused: &["@storybook/addon-a11y", "@storybook/addon-links", "msw"],
        scripts: r#""storybook": "storybook dev", "dev": "vite""#,
        files: &[
            (".storybook/main.ts", "export default { framework: '@storybook/react-vite', stories: ['../src/**/*.stories.tsx'], addons: ['@storybook/addon-docs'] };"),
            ("index.html", r#"<script type="module" src="/src/main.tsx"></script>"#),
            ("src/main.tsx", "import React from 'react'; React;"),
            ("src/a.stories.tsx", "import type { Meta } from '@storybook/react-vite'; export default {} as Meta;"),
        ],
    },
    Project {
        name: "babel",
        used: &["@babel/cli", "@babel/core", "@babel/preset-env", "@babel/plugin-transform-runtime", "@babel/runtime", "core-js"],
        unused: &["@babel/preset-typescript", "@babel/polyfill", "babel-plugin-lodash"],
        scripts: r#""build": "babel src -d lib""#,
        files: &[
            ("src/index.js", "export const a = [1].at(0);"),
            ("babel.config.json", r#"{ "presets": [["@babel/preset-env", { "useBuiltIns": "usage", "corejs": 3 }]], "plugins": ["@babel/plugin-transform-runtime"] }"#),
        ],
    },
    Project {
        name: "server",
        used: &["fastify", "drizzle-orm", "drizzle-kit", "pg", "pino-pretty", "pino", "tsx", "@biomejs/biome"],
        unused: &["mysql2", "prisma", "ts-node", "eslint"],
        scripts: r#""dev": "tsx watch src/index.ts", "lint": "biome check", "migrate": "drizzle-kit push ""#,
        files: &[
            ("src/index.ts", "import fastify from 'fastify'; import pino from 'pino'; import { drizzle } from 'drizzle-orm/node-postgres'; import { Pool } from 'pg'; fastify({ logger: pino({ transport: { target: 'pino-pretty' } }) }); drizzle(new Pool());"),
            ("drizzle.config.ts", "import { defineConfig } from 'drizzle-kit'; export default defineConfig({ dialect: 'postgresql', schema: './src/schema.ts' });"),
            ("src/schema.ts", "import { pgTable } from 'drizzle-orm/pg-core'; export const a = pgTable('a', {});"),
            ("biome.json", "{}"),
        ],
    },
    Project {
        name: "ci",
        used: &["codecov", "semantic-release", "@semantic-release/git", "commitlint", "@commitlint/config-conventional", "playwright"],
        unused: &["coveralls", "@semantic-release/exec", "standard-version"],
        scripts: "",
        files: &[
            (".github/workflows/ci.yml", "jobs:\n  a:\n    steps:\n      - run: npx codecov\n      - run: |\n          npx playwright install\n          npx semantic-release\n      - run: npx commitlint --from HEAD\n"),
            (".releaserc.json", r#"{ "plugins": ["@semantic-release/git"] }"#),
            ("commitlint.config.js", "module.exports = { extends: ['@commitlint/config-conventional'] };"),
        ],
    },
    // Names that only look like a use.
    Project {
        name: "words",
        used: &["debug"],
        unused: &["chalk", "left-pad", "glob", "open"],
        scripts: r#""open": "node index.js""#,
        files: &[
            ("index.js", "// import chalk from 'chalk'\nrequire('debug'); const open = 1; const glob = { open }; console.log('chalk', glob);"),
            ("README.md", "Install `left-pad` and `chalk`."),
        ],
    },
];

fn write(dir: &Path, file: &str, content: &str) {
    let path = dir.join(file);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

fn find_unused(project: &Project, is_installed: bool) -> BTreeSet<String> {
    let name = format!(
        "depclean-unused-{}-{}-{is_installed}",
        process::id(),
        project.name
    );
    let dir = env::temp_dir().join(name);
    let names = || project.used.iter().chain(project.unused);
    let listed: Vec<String> = names().map(|name| format!("\n\"{name}\": \"1\"")).collect();
    let manifest = format!(
        "{{ \"scripts\": {{ {} }}, \"dependencies\": {{{}\n}} }}",
        project.scripts,
        listed.join(","),
    );
    write(&dir, "package.json", &manifest);
    for (file, content) in project.files {
        write(&dir, file, content);
    }
    if is_installed {
        for name in names() {
            let manifest = match *name {
                "@changesets/cli" => r#"{ "bin": { "changeset": "bin.js" } }"#.to_string(),
                "@nestjs/cli" => r#"{ "bin": { "nest": "bin.js" } }"#.to_string(),
                "@nestjs/core" => r#"{ "peerDependencies": { "reflect-metadata": "1", "rxjs": "1" } }"#.to_string(),
                "babel-loader" => r#"{ "peerDependencies": { "@babel/core": "1" } }"#.to_string(),
                "next" => r#"{ "bin": { "next": "bin.js" }, "peerDependencies": { "react": "1", "react-dom": "1" } }"#.to_string(),
                "typescript" => r#"{ "bin": { "tsc": "bin.js" } }"#.to_string(),
                "webpack" => r#"{ "bin": { "webpack": "bin.js" }, "peerDependenciesMeta": { "webpack-cli": { "optional": true } } }"#.to_string(),
                "webpack-cli" => r#"{ "bin": { "webpack-cli": "bin.js" } }"#.to_string(),
                "@tailwindcss/postcss" => r#"{ "dependencies": { "tailwindcss": "1" } }"#.to_string(),
                "@angular/cli" => r#"{ "bin": { "ng": "bin.js" } }"#.to_string(),
                "@angular/build" => r#"{ "peerDependencies": { "@angular/compiler-cli": "1", "karma": "1", "less": "1", "typescript": "1" }, "peerDependenciesMeta": { "karma": { "optional": true }, "less": { "optional": true } } }"#.to_string(),
                "@babel/cli" => r#"{ "bin": { "babel": "bin.js" }, "peerDependencies": { "@babel/core": "1" } }"#.to_string(),
                "@biomejs/biome" => r#"{ "bin": { "biome": "bin.js" } }"#.to_string(),
                name if name.starts_with('@') => "{}".to_string(),
                name => format!(r#"{{ "bin": {{ "{name}": "bin.js" }} }}"#),
            };
            write(
                &dir,
                &format!("node_modules/{name}/package.json"),
                &manifest,
            );
            write(&dir, &format!("node_modules/{name}/index.js"), "");
        }
    }
    let output = depclean::run(&[dir.to_string_lossy().into_owned()]).unwrap();
    fs::remove_dir_all(&dir).unwrap();
    let lines = output
        .report
        .lines()
        .filter(|line| line.contains("  package.json:"));
    lines
        .filter_map(|line| line.split_whitespace().next())
        .map(String::from)
        .collect()
}

#[test]
fn finds_exactly_the_unused_ones() {
    let mut problems = Vec::new();
    for project in PROJECTS {
        let expected: BTreeSet<String> = project.unused.iter().map(ToString::to_string).collect();
        for is_installed in [false, true] {
            let found = find_unused(project, is_installed);
            let missed: Vec<_> = expected.difference(&found).collect();
            let wrong: Vec<_> = found.difference(&expected).collect();
            if !missed.is_empty() || !wrong.is_empty() {
                problems.push(format!(
                    "{} (installed: {is_installed}): missed {missed:?}, wrong {wrong:?}",
                    project.name
                ));
            }
        }
    }
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}

#[test]
fn finds_them_in_each_workspace() {
    let dir = env::temp_dir().join(format!("depclean-unused-{}-workspaces", process::id()));
    let files = [
        (
            "package.json",
            r#"{ "workspaces": ["packages/*", "apps/*"], "scripts": { "build": "turbo build" }, "devDependencies": { "turbo": "1", "typescript": "1", "nx": "1" } }"#,
        ),
        (
            "packages/ui/package.json",
            r#"{ "name": "@a/ui", "main": "index.tsx", "dependencies": { "react": "1", "clsx": "1", "dayjs": "1" } }"#,
        ),
        (
            "packages/ui/index.tsx",
            "import React from 'react'; import clsx from 'clsx'; export const a = clsx(React);",
        ),
        (
            "packages/eslint-config/package.json",
            r#"{ "name": "@a/eslint-config", "dependencies": { "eslint-plugin-import": "1" } }"#,
        ),
        (
            "packages/eslint-config/base.js",
            "module.exports = { plugins: ['import'] };",
        ),
        (
            "apps/web/package.json",
            r#"{ "name": "web", "scripts": { "build": "tsc" }, "dependencies": { "@a/ui": "*", "clsx": "1", "dayjs": "1" }, "devDependencies": { "@a/eslint-config": "*" } }"#,
        ),
        (
            "apps/web/index.ts",
            "import { a } from '@a/ui'; import dayjs from 'dayjs'; dayjs(a);",
        ),
        (
            "apps/web/.eslintrc.js",
            "module.exports = { extends: ['@a/eslint-config/base'] };",
        ),
    ];
    for (file, content) in files {
        write(&dir, file, content);
    }
    let output = depclean::run(&[dir.to_string_lossy().into_owned()]).unwrap();
    fs::remove_dir_all(&dir).unwrap();
    let lines = output
        .report
        .lines()
        .filter(|line| line.contains("package.json:") && line.starts_with("  "));
    let found = lines.filter_map(|line| {
        let mut parts = line.split_whitespace();
        Some((parts.next()?, parts.next()?.split(':').next()?))
    });
    let expected = [
        ("clsx", "apps/web/package.json"),
        ("dayjs", "packages/ui/package.json"),
        ("nx", "package.json"),
    ];
    assert_eq!(found.collect::<BTreeSet<_>>(), BTreeSet::from(expected));
}

/// Something that takes time for each pair of files, or worse, takes minutes here.
#[test]
fn many_files_take_little_time() {
    let dir = env::temp_dir().join(format!("depclean-unused-{}-many", process::id()));
    write(
        &dir,
        "package.json",
        r#"{ "main": "src/0.js", "dependencies": { "used": "1", "unused": "1" } }"#,
    );
    write(
        &dir,
        "vite.config.js",
        "import { a } from './src/0.js'; export default a;",
    );
    for index in 0..3000 {
        let next = index + 1;
        let source = format!(
            "import {{ a as b }} from './{next}.js'; import 'used'; export const a = [b, b];"
        );
        write(&dir, &format!("src/{index}.js"), &source);
    }
    write(&dir, "src/3000.js", "export const a = 1;");
    let start = std::time::Instant::now();
    let output = depclean::run(&[dir.to_string_lossy().into_owned()]).unwrap();
    let time = start.elapsed();
    fs::remove_dir_all(&dir).unwrap();
    assert!(
        output.report.contains("Unused dependencies (1)\n  unused"),
        "{}",
        output.report
    );
    assert!(time.as_secs() < 20, "{time:?}");
}
