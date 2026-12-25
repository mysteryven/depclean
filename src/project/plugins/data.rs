//! The plugins that are nothing but names and patterns.

use super::{Plugin, PLUGIN};

pub const PLUGINS: &[Plugin] = &[
    Plugin {
        name: "astro-db",
        enablers: &["@astrojs/db"],
        entry: &["db/config.{js,ts}", "db/seed.{js,ts}"],
        ..PLUGIN
    },
    Plugin {
        name: "babel-node",
        enablers: &["@babel/node"],
        ..PLUGIN
    },
    Plugin {
        name: "bumpp",
        enablers: &["bumpp"],
        entry: &["package.json", ".bumprc", ".config/bumprc", ".bumprc.{json,jsonc,json5,yaml,yml,js,ts,mjs,cjs,mts,cts,toml}", "bump.config.{js,ts,mjs,cjs,mts,cts}", ".config/bumprc.{json,jsonc,json5,yaml,yml,js,ts,mjs,cjs,mts,cts,toml}"],
        ..PLUGIN
    },
    Plugin {
        name: "changelogen",
        enablers: &["changelogen"],
        is_root_only: true,
        entry: &["package.json", ".changelogrc", ".config/changelogrc", ".changelogrc.{json,jsonc,json5,yaml,yml,js,ts,mjs,cjs,mts,cts,toml}", "changelog.config.{js,ts,mjs,cjs,mts,cts}", ".config/changelogrc.{json,jsonc,json5,yaml,yml,js,ts,mjs,cjs,mts,cts,toml}"],
        ..PLUGIN
    },
    Plugin {
        name: "changelogithub",
        enablers: &["changelogithub"],
        is_root_only: true,
        entry: &["package.json", ".changelogithubrc", ".config/changelogithubrc", ".changelogithubrc.{json,jsonc,json5,yaml,yml,js,ts,mjs,cjs,mts,cts,toml}", "changelogithub.config.{js,ts,mjs,cjs,mts,cts}", ".config/changelogithubrc.{json,jsonc,json5,yaml,yml,js,ts,mjs,cjs,mts,cts,toml}"],
        ..PLUGIN
    },
    Plugin {
        name: "create-typescript-app",
        enablers: &["create-typescript-app"],
        entry: &["create-typescript-app.config.{js,cjs,mjs,ts}"],
        ..PLUGIN
    },
    Plugin {
        name: "danger",
        enablers: &["danger"],
        entry: &["dangerfile.{js,cjs,mjs,ts,mts}", "Dangerfile.{js,mjs,ts,mts}"],
        ..PLUGIN
    },
    Plugin {
        name: "dependency-cruiser",
        enablers: &["dependency-cruiser"],
        entry: &[".dependency-cruiser.{js,cjs,mjs,json}"],
        ..PLUGIN
    },
    Plugin {
        name: "eve",
        enablers: &["eve"],
        entry: &["{evals,agents/*/evals}/evals.config.ts", "{evals,agents/*/evals}/**/*.eval.ts"],
        production: &["{,agent/,agents/*/,agents/*/agent/}{agent,instructions,instrumentation,memory,sandbox}.{js,jsx,ts,tsx,mjs,cjs,mts,cts}", "{,agent/,agents/*/,agents/*/agent/}{instructions,instrumentation,memory}/*.{js,jsx,ts,tsx,mjs,cjs,mts,cts}", "{,agent/,agents/*/,agents/*/agent/}sandbox/sandbox.{js,jsx,ts,tsx,mjs,cjs,mts,cts}", "{,agent/,agents/*/,agents/*/agent/}sandbox/workspace/**/*.{js,jsx,ts,tsx,mjs,cjs,mts,cts}", "{,agent/,agents/*/,agents/*/agent/}{channels,connections,hooks,skills,tools,schedules}/**/*.{js,jsx,ts,tsx,mjs,cjs,mts,cts}", "{,agent/,agents/*/,agents/*/agent/}subagents/*.{js,jsx,ts,tsx,mjs,cjs,mts,cts}", "{,agent/,agents/*/,agents/*/agent/}+(subagents/*/|extensions/*/subagents/*/)subagents/*.{js,jsx,ts,tsx,mjs,cjs,mts,cts}", "{,agent/,agents/*/,agents/*/agent/}+(subagents/*/|extensions/*/subagents/*/){agent,instructions,memory,sandbox}.{js,jsx,ts,tsx,mjs,cjs,mts,cts}", "{,agent/,agents/*/,agents/*/agent/}+(subagents/*/|extensions/*/subagents/*/){instructions,memory}/*.{js,jsx,ts,tsx,mjs,cjs,mts,cts}", "{,agent/,agents/*/,agents/*/agent/}+(subagents/*/|extensions/*/subagents/*/)sandbox/sandbox.{js,jsx,ts,tsx,mjs,cjs,mts,cts}", "{,agent/,agents/*/,agents/*/agent/}+(subagents/*/|extensions/*/subagents/*/)sandbox/workspace/**/*.{js,jsx,ts,tsx,mjs,cjs,mts,cts}", "{,agent/,agents/*/,agents/*/agent/}+(subagents/*/|extensions/*/subagents/*/){connections,hooks,skills,tools}/**/*.{js,jsx,ts,tsx,mjs,cjs,mts,cts}", "{{,agent/,agents/*/,agents/*/agent/},{,agent/,agents/*/,agents/*/agent/}+(subagents/*/|extensions/*/subagents/*/)}extensions/*.{js,jsx,ts,tsx,mjs,cjs,mts,cts}", "{{,agent/,agents/*/,agents/*/agent/},{,agent/,agents/*/,agents/*/agent/}+(subagents/*/|extensions/*/subagents/*/)}extensions/*/{extension,instructions}.{js,jsx,ts,tsx,mjs,cjs,mts,cts}", "{{,agent/,agents/*/,agents/*/agent/},{,agent/,agents/*/,agents/*/agent/}+(subagents/*/|extensions/*/subagents/*/)}extensions/*/instructions/*.{js,jsx,ts,tsx,mjs,cjs,mts,cts}", "{{,agent/,agents/*/,agents/*/agent/},{,agent/,agents/*/,agents/*/agent/}+(subagents/*/|extensions/*/subagents/*/)}extensions/*/{channels,connections,hooks,skills,tools,schedules}/**/*.{js,jsx,ts,tsx,mjs,cjs,mts,cts}", "{{,agent/,agents/*/,agents/*/agent/},{,agent/,agents/*/,agents/*/agent/}+(subagents/*/|extensions/*/subagents/*/)}extensions/*/subagents/*.{js,jsx,ts,tsx,mjs,cjs,mts,cts}"],
        ..PLUGIN
    },
    Plugin {
        name: "execa",
        enablers: &["execa"],
        ..PLUGIN
    },
    Plugin {
        name: "expressive-code",
        enablers: &["astro-expressive-code", "rehype-expressive-code", "@astrojs/starlight"],
        entry: &["ec.config.{js,mjs,cjs,ts}"],
        ..PLUGIN
    },
    Plugin {
        name: "fumadocs",
        enablers: &["fumadocs-core", "fumadocs-mdx", "fumadocs-ui"],
        entry: &["source.config.{js,ts,mjs}", "content/**/*.mdx"],
        ..PLUGIN
    },
    Plugin {
        name: "i18next-parser",
        enablers: &["i18next-parser"],
        entry: &["i18next-parser.config.{js,mjs,json,ts,yaml,yml}"],
        ..PLUGIN
    },
    Plugin {
        name: "kysely-codegen",
        enablers: &["kysely-codegen"],
        entry: &[".kysely-codegenrc.{js,ts,cjs}", ".config/kysely-codegenrc.{js,ts,cjs}", "kysely-codegen.config.{js,ts,cjs}"],
        ..PLUGIN
    },
    Plugin {
        name: "lingui",
        enablers: &["@lingui/cli"],
        entry: &["lingui.config.{js,cjs,ts,mjs}", ".linguirc.{js,ts}"],
        ..PLUGIN
    },
    Plugin {
        name: "lockfile-lint",
        enablers: &["lockfile-lint"],
        entry: &["package.json", ".lockfile-lintrc", ".config/lockfile-lintrc", ".lockfile-lintrc.{json,yaml,yml,js,ts,cjs,mjs,toml}", "lockfile-lint.config.{js,ts,cjs,mjs}", ".config/lockfile-lintrc.{json,yaml,yml,js,ts,cjs,mjs,toml}"],
        ..PLUGIN
    },
    Plugin {
        name: "lost-pixel",
        enablers: &["lost-pixel"],
        entry: &["lostpixel.config.{js,ts}"],
        ..PLUGIN
    },
    Plugin {
        name: "mastra",
        enablers: &["mastra"],
        production: &["src/mastra/index.{js,ts}", "src/mastra/{storage,observability,logger,server,studio}.{js,ts,mjs,mts}", "src/mastra/workflows/*.{js,ts}", "src/mastra/{,agents/*/}tools/**/*.{js,ts}", "src/mastra/agents/*/*(subagents/*/){config,instructions,memory,workspace}.{js,ts}", "src/mastra/agents/*/*(subagents/*/){tools,scorers,skills,processors/input,processors/output}/*.{js,ts}", "src/mastra/agents/*/*(subagents/*/)schedules/**/*.{js,ts}", "!src/mastra/**/*.{test,spec}.{js,ts}", "!src/mastra/**/__tests__/**"],
        ..PLUGIN
    },
    Plugin {
        name: "nano-spawn",
        enablers: &["nano-spawn"],
        ..PLUGIN
    },
    Plugin {
        name: "next-intl",
        enablers: &["next-intl"],
        production: &["{src/,}i18n/request.{js,jsx,ts,tsx}"],
        ..PLUGIN
    },
    Plugin {
        name: "node-modules-inspector",
        enablers: &["node-modules-inspector"],
        config: &["node-modules-inspector.config", "node-modules-inspector.config.{json,ts,mts,cts,js,mjs,cjs}"],
        ..PLUGIN
    },
    Plugin {
        name: "nuxtjs-i18n",
        enablers: &["@nuxtjs/i18n"],
        entry: &["i18n.config.{js,mjs,ts}", "i18n/i18n.config.{js,mjs,ts}"],
        ..PLUGIN
    },
    Plugin {
        name: "openapi-ts",
        enablers: &["@hey-api/openapi-ts"],
        entry: &["package.json", ".openapi-tsrc", ".config/openapi-tsrc", ".openapi-tsrc.{json,jsonc,json5,yaml,yml,js,ts,mjs,cjs,mts,cts,toml}", "openapi-ts.config.{js,ts,mjs,cjs,mts,cts}", ".config/openapi-tsrc.{json,jsonc,json5,yaml,yml,js,ts,mjs,cjs,mts,cts,toml}"],
        ..PLUGIN
    },
    Plugin {
        name: "oxfmt",
        enablers: &["oxfmt"],
        entry: &["**/.oxfmtrc.json", "**/.oxfmtrc.jsonc", "**/oxfmt.config.{ts,mts}"],
        ..PLUGIN
    },
    Plugin {
        name: "playwright-test",
        enablers: &["playwright-test"],
        ..PLUGIN
    },
    Plugin {
        name: "plop",
        enablers: &["plop"],
        entry: &["plopfile.{cjs,mjs,js,ts}"],
        ..PLUGIN
    },
    Plugin {
        name: "purgecss",
        enablers: &["purgecss", "@fullhuman/postcss-purgecss"],
        entry: &["purgecss.config.js"],
        ..PLUGIN
    },
    Plugin {
        name: "react-email",
        enablers: &["react-email"],
        entry: &["emails/**/*.tsx"],
        ..PLUGIN
    },
    Plugin {
        name: "remix",
        enablers: &["@remix-run/dev"],
        entry: &["remix.config.{js,cjs,mjs}", "remix.init/index.js"],
        production: &["app/root.{js,jsx,ts,tsx}", "app/entry.{client,server}.{js,jsx,ts,tsx}", "app/routes/**/*.{js,jsx,ts,tsx}", "server.{js,ts}"],
        ..PLUGIN
    },
    Plugin {
        name: "rslint",
        enablers: &["@rslint/core"],
        entry: &["rslint.config.{js,mjs,ts,mts}"],
        ..PLUGIN
    },
    Plugin {
        name: "sentry",
        enablers: &["@sentry/*"],
        production: &["sentry.{client,server,edge}.config.{js,ts}"],
        ..PLUGIN
    },
    Plugin {
        name: "steiger",
        enablers: &["steiger"],
        entry: &[".steigerrc", ".config/steigerrc", ".steigerrc.{json,yaml,yml,js,ts,cjs,mjs}", "steiger.config.{js,ts,cjs,mjs}", ".config/steigerrc.{json,yaml,yml,js,ts,cjs,mjs}"],
        ..PLUGIN
    },
    Plugin {
        name: "svelte",
        enablers: &["svelte"],
        entry: &["svelte.config.js", "vite.config.{js,mjs,ts,cjs,mts,cts}"],
        ..PLUGIN
    },
    Plugin {
        name: "svgo",
        enablers: &["svgo", "@svgr/plugin-svgo"],
        entry: &["svgo.config.{js,cjs,mjs}"],
        ..PLUGIN
    },
    Plugin {
        name: "syncpack",
        enablers: &["syncpack"],
        entry: &["package.json", ".syncpackrc", ".config/syncpackrc", ".syncpackrc.{json,yaml,yml,js,ts,cjs,mjs}", "syncpack.config.{js,ts,cjs,mjs}", ".config/syncpackrc.{json,yaml,yml,js,ts,cjs,mjs}"],
        ..PLUGIN
    },
    Plugin {
        name: "tailwind",
        enablers: &["tailwindcss", "@tailwindcss/vite", "@tailwindcss/webpack", "@tailwindcss/postcss", "@tailwindcss/cli"],
        entry: &["tailwind.config.{js,cjs,mjs,ts,cts,mts}"],
        ..PLUGIN
    },
    Plugin {
        name: "temporal",
        enablers: &["@temporalio/worker"],
        production: &["src/workflows{,/index}.{js,cjs,mjs,ts,cts,mts}"],
        ..PLUGIN
    },
    Plugin {
        name: "ts-node",
        enablers: &["ts-node"],
        ..PLUGIN
    },
    Plugin {
        name: "unplugin-auto-import",
        enablers: &["unplugin-auto-import"],
        ..PLUGIN
    },
    Plugin {
        name: "unplugin-vue-components",
        enablers: &["unplugin-vue-components"],
        ..PLUGIN
    },
    Plugin {
        name: "unplugin-vue-i18n",
        enablers: &["@intlify/unplugin-vue-i18n"],
        ..PLUGIN
    },
    Plugin {
        name: "unplugin-vue-markdown",
        enablers: &["unplugin-vue-markdown"],
        ..PLUGIN
    },
    Plugin {
        name: "unplugin-vue-router",
        enablers: &["unplugin-vue-router"],
        production: &["src/pages/**/*.{vue,md}"],
        ..PLUGIN
    },
    Plugin {
        name: "vercel-og",
        enablers: &["next", "@vercel/og"],
        production: &["{src/,}pages/api/og.{jsx,tsx}", "{src/,}app/api/og/route.{jsx,tsx}"],
        ..PLUGIN
    },
    Plugin {
        name: "vike",
        enablers: &["vike"],
        production: &["{pages,renderer}/**/+*.{js,jsx,ts,tsx,vue,react,solid}", "*/{pages,renderer}/**/+*.{js,jsx,ts,tsx,vue,react,solid}"],
        ..PLUGIN
    },
    Plugin {
        name: "vite-plus",
        enablers: &["vite-plus"],
        entry: &["vite.config.{js,mjs,ts,cjs,mts,cts}"],
        ..PLUGIN
    },
    Plugin {
        name: "vite-pwa-assets-generator",
        enablers: &["@vite-pwa/assets-generator"],
        entry: &["pwa-assets.config.{js,cjs,mjs,ts,cts,mts}"],
        ..PLUGIN
    },
    Plugin {
        name: "vitepress",
        enablers: &["vitepress"],
        entry: &[".vitepress/config.{js,ts,mjs,mts,cjs,cts}", ".vitepress/config/index.{js,ts,mjs,mts,cjs,cts}", ".vitepress/theme/index.{js,ts,mjs,mts}", r"**/*\[*\]*.paths.{js,ts,mjs,mts}", r"**/*\[*\]*/**/*.paths.{js,ts,mjs,mts}"],
        ..PLUGIN
    },
    Plugin {
        name: "zx",
        enablers: &["zx"],
        ..PLUGIN
    },
];
