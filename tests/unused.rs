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
