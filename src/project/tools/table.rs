//! What is known about each tool. What its configuration means is in `read.rs`.

use super::{
    apps, codegen, deploy, git_hooks, jest, linters, programs, tasks, testing, vite, web, Tool,
    TOOL,
};

/// Where tools with https://github.com/cosmiconfig/cosmiconfig look for their
/// configuration, besides `package.json`.
macro_rules! cosmiconfig {
    ($name:literal) => {
        concat!(
            "{{.,.config/}",
            $name,
            "rc{,.{json,yaml,yml,js,ts,cjs,mjs}},",
            $name,
            ".config.{js,ts,cjs,mjs}}"
        )
    };
}

pub fn find(name: &str) -> &'static Tool {
    let mut tools = TOOLS.iter();
    tools
        .find(|tool| tool.name == name)
        .expect("the table has the tool")
}

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "angular",
        packages: &["@angular/cli"],
        config: &["angular.json"],
        ..TOOL
    },
    Tool {
        name: "astro",
        packages: &["astro"],
        config: &["astro.config.{js,cjs,mjs,ts,mts}"],
        entry: &[web::ASTRO_ENTRY],
        production: &[
        "src/pages/**/*.{astro,mdx,js,ts}",
        "!src/pages/**/_*",
        "!src/pages/**/_*/**",
        "src/content/**/*.mdx",
        "src/{middleware,middleware/index,actions/index}.{js,ts}",
        "src/live.config.{js,mjs,mts,ts}",
    ],
        ..TOOL
    },
    Tool {
        name: "astro-db",
        packages: &["@astrojs/db"],
        entry: &["db/config.{js,ts}", "db/seed.{js,ts}"],
        ..TOOL
    },
    Tool {
        name: "astro-og-canvas",
        packages: &["astro-og-canvas"],
        ..TOOL
    },
    Tool {
        name: "ava",
        packages: &["ava"],
        config: &["ava.config.{js,cjs,mjs}", "package.json"],
        entry: &[
        "test.{js,cjs,mjs,ts}",
        "{src,source}/test.{js,cjs,mjs,ts}",
        "**/__tests__/**/*.{js,cjs,mjs,ts}",
        "**/*.spec.{js,cjs,mjs,ts}",
        "**/*.test.{js,cjs,mjs,ts}",
        "**/test-*.{js,cjs,mjs,ts}",
        "**/test/**/*.{js,cjs,mjs,ts}",
        "**/tests/**/*.{js,cjs,mjs,ts}",
        "!**/__tests__/**/__{helper,fixture}?(s)__/**/*",
        "!**/test?(s)/**/{helper,fixture}?(s)/**/*",
    ],
        ..TOOL
    },
    Tool {
        name: "aws-cdk",
        packages: &["aws-cdk", "aws-cdk-lib"],
        config: &["cdk.json"],
        ..TOOL
    },
    Tool {
        name: "babel",
        packages: &["@babel/*"],
        config: &[
        "babel.config.{json,js,cjs,mjs,cts,ts,mts}",
        ".babelrc.{json,js,cjs,mjs,cts}",
        ".babelrc",
        "package.json",
    ],
        ..TOOL
    },
    Tool {
        name: "babel-node",
        packages: &["@babel/node"],
        ..TOOL
    },
    Tool {
        name: "biome",
        packages: &["@biomejs/biome"],
        config: linters::BIOME_FILES,
        ..TOOL
    },
    Tool {
        name: "borp",
        packages: &["borp"],
        config: &[".borp.{yaml,yml}"],
        entry: &[testing::BORP_TESTS],
        ..TOOL
    },
    Tool {
        name: "buf",
        packages: &["@bufbuild/buf", "@bufbuild/protoc-gen-es"],
        config: &["buf.gen.yaml"],
        ..TOOL
    },
    Tool {
        name: "bumpp",
        packages: &["bumpp"],
        entry: &["package.json", ".bumprc", ".config/bumprc", ".bumprc.{json,jsonc,json5,yaml,yml,js,ts,mjs,cjs,mts,cts,toml}", "bump.config.{js,ts,mjs,cjs,mts,cts}", ".config/bumprc.{json,jsonc,json5,yaml,yml,js,ts,mjs,cjs,mts,cts,toml}"],
        ..TOOL
    },
    Tool {
        name: "bun",
        config: &["bunfig.toml"],
        ..TOOL
    },
    Tool {
        name: "capacitor",
        packages: &["@capacitor/*"],
        config: &["capacitor.config.{json,js,ts}"],
        ..TOOL
    },
    Tool {
        name: "changelogen",
        packages: &["changelogen"],
        is_root_only: true,
        entry: &["package.json", ".changelogrc", ".config/changelogrc", ".changelogrc.{json,jsonc,json5,yaml,yml,js,ts,mjs,cjs,mts,cts,toml}", "changelog.config.{js,ts,mjs,cjs,mts,cts}", ".config/changelogrc.{json,jsonc,json5,yaml,yml,js,ts,mjs,cjs,mts,cts,toml}"],
        ..TOOL
    },
    Tool {
        name: "changelogithub",
        packages: &["changelogithub"],
        is_root_only: true,
        entry: &["package.json", ".changelogithubrc", ".config/changelogithubrc", ".changelogithubrc.{json,jsonc,json5,yaml,yml,js,ts,mjs,cjs,mts,cts,toml}", "changelogithub.config.{js,ts,mjs,cjs,mts,cts}", ".config/changelogithubrc.{json,jsonc,json5,yaml,yml,js,ts,mjs,cjs,mts,cts,toml}"],
        ..TOOL
    },
    Tool {
        name: "changesets",
        packages: &["@changesets/cli"],
        is_root_only: true,
        config: &[".changeset/config.json"],
        ..TOOL
    },
    Tool {
        name: "cloudflare",
        packages: &["cf"],
        config: &["cloudflare.config.ts"],
        ..TOOL
    },
    Tool {
        name: "commitizen",
        packages: &["commitizen"],
        is_root_only: true,
        key: Some("config.commitizen"),
        config: &[".czrc", ".cz.json", "package.json"],
        ..TOOL
    },
    // See https://commitlint.js.org/reference/configuration.html.
    Tool {
        name: "commitlint",
        packages: &["@commitlint/cli"],
        config: &[
        "package.{json,yaml}",
        cosmiconfig!("commitlint"),
        "{{.,.config/}commitlintrc,commitlint.config}.{cts,mts}",
    ],
        ..TOOL
    },
    Tool {
        name: "convex",
        packages: &["convex"],
        config: &["convex.json"],
        production: &["convex/**/*.{js,ts}"],
        ..TOOL
    },
    Tool {
        name: "create-typescript-app",
        packages: &["create-typescript-app"],
        entry: &["create-typescript-app.config.{js,cjs,mjs,ts}"],
        ..TOOL
    },
    Tool {
        name: "cspell",
        packages: &["cspell"],
        config: &[
        "package.json",
        "{,.config/}{.,}cspell.config.{js,cjs,mjs,ts,cts,mts,json,jsonc,yaml,yml,toml}",
        "{.,}cspell.{jsonc,yaml,yml}",
        "{,.vscode/,.config/}{.c,c}{s,S}pell.json",
        ".config/{.,}cspell.jsonc",
        ".config/cspell.{yaml,yml}",
    ],
        ..TOOL
    },
    Tool {
        name: "cucumber",
        packages: &["@cucumber/cucumber"],
        config: &["cucumber.{json,yaml,yml,js,cjs,mjs}"],
        entry: &["features/**/*.@(js|cjs|mjs)"],
        ..TOOL
    },
    Tool {
        name: "cypress",
        packages: &["cypress"],
        config: &["cypress.config.{js,ts,mjs,cjs}"],
        entry: &[
        testing::CYPRESS_TESTS,
        testing::CYPRESS_E2E,
        "cypress/support/commands.{js,ts}",
        testing::CYPRESS_COMPONENT,
        // Before version 10.
        "cypress/plugins/index.js",
    ],
        ..TOOL
    },
    Tool {
        name: "danger",
        packages: &["danger"],
        entry: &["dangerfile.{js,cjs,mjs,ts,mts}", "Dangerfile.{js,mjs,ts,mts}"],
        ..TOOL
    },
    Tool {
        name: "dependency-cruiser",
        packages: &["dependency-cruiser"],
        entry: &[".dependency-cruiser.{js,cjs,mjs,json}"],
        ..TOOL
    },
    // See https://docusaurus.io/docs/configuration.
    Tool {
        name: "docusaurus",
        packages: &["@docusaurus/core"],
        config: &["docusaurus.config.{js,cjs,mjs,ts,cts,mts}"],
        production: &[
        "src/{pages,theme}/**/*.{js,ts,jsx,tsx}",
        "{blog,docs}/**/*.mdx",
        "versioned_docs/**/*.{mdx,jsx,tsx}",
    ],
        ..TOOL
    },
    Tool {
        name: "drizzle",
        packages: &["drizzle-kit"],
        config: &["drizzle.config.{ts,js,json}"],
        ..TOOL
    },
    Tool {
        name: "electron-builder",
        packages: &["electron-builder"],
        key: Some("build"),
        config: &[
        "package.json",
        "electron-builder.{yml,yaml,json,json5,toml,js,cjs,ts}",
    ],
        ..TOOL
    },
    Tool {
        name: "electron-forge",
        packages: &["@electron-forge/cli"],
        key: Some("config.forge"),
        config: &["package.json", "forge.config.{js,mjs,cjs,ts,mts,cts}"],
        ..TOOL
    },
    Tool {
        name: "electron-vite",
        packages: &["electron-vite"],
        config: &["electron.vite.config.{js,mjs,cjs,ts,mts,cts}"],
        production: &[
        "src/main/index.{js,mjs,cjs,ts,mts,cts}",
        "src/preload/index.{js,mjs,cjs,ts,mts,cts}",
        "src/renderer/index.html",
    ],
        ..TOOL
    },
    Tool {
        name: "eleventy",
        packages: &["@11ty/eleventy"],
        config: &[".eleventy.js", "eleventy.config.{js,cjs,mjs}"],
        production: &[
        "posts/**/*.11tydata.{js,cjs,mjs}",
        "_data/**/*.{js,cjs,mjs}",
    ],
        ..TOOL
    },
    Tool {
        name: "ember",
        packages: &["ember-cli", "ember-source"],
        key: Some("ember-addon"),
        config: &["package.json"],
        entry: &["{ember-cli-build,testem}.{js,cjs,mjs}", "config/*.js", "blueprints/*/index.js", "server/index.js", "server/{mocks,proxies}/**/*.js", "tests/test-helper.{js,ts}", "tests/**/*{-,.}test.{js,ts,gjs,gts}", "tests/dummy/config/*.js", "tests/dummy/app/styles/app.{css,scss,sass,less,styl}", "tests/dummy/app/{app,router,resolver}.{js,ts}", "tests/dummy/app/{adapters,components,controllers,helpers,initializers,instance-initializers,locations,models,modifiers,routes,serializers,services,templates,transforms}/**/*.{js,ts,gjs,gts}", "addon-test-support/**/*.{js,ts,gjs,gts}"],
        production: &["app/styles/app.{css,scss,sass,less,styl}", "app/{app,router,resolver}.{js,ts}", "app/{adapters,components,controllers,helpers,initializers,instance-initializers,locations,models,modifiers,routes,serializers,services,templates,transforms}/**/*.{js,ts,gjs,gts}", "addon/**/*.{js,ts,gjs,gts}"],
        project: &["!blueprints/*/files/**"],
        ..TOOL
    },
    Tool {
        name: "ember-template-lint",
        packages: &["ember-template-lint"],
        config: &[".template-lintrc.{js,cjs,mjs}"],
        ..TOOL
    },
    Tool {
        name: "esbuild",
        packages: &["esbuild"],
        config: &[
        "esbuild.config.{js,mjs,cjs,ts,mts,cts}",
        "esbuild.{js,mjs,cjs,ts,mts,cts}",
    ],
        ..TOOL
    },
    Tool {
        name: "eslint",
        packages: &["eslint", "@eslint/js"],
        key: Some("eslintConfig"),
        config: &[
        "eslint.config.{js,cjs,mjs,ts,cts,mts}",
        ".eslintrc",
        ".eslintrc.{js,json,cjs}",
        ".eslintrc.{yml,yaml}",
        "package.json",
    ],
        ..TOOL
    },
    Tool {
        name: "evalite",
        packages: &["evalite"],
        config: &["evalite.config.{ts,mts,js,mjs}"],
        entry: &[testing::EVALS],
        ..TOOL
    },
    Tool {
        name: "eve",
        packages: &["eve"],
        entry: &["{evals,agents/*/evals}/evals.config.ts", "{evals,agents/*/evals}/**/*.eval.ts"],
        production: &["{,agent/,agents/*/,agents/*/agent/}{agent,instructions,instrumentation,memory,sandbox}.{js,jsx,ts,tsx,mjs,cjs,mts,cts}", "{,agent/,agents/*/,agents/*/agent/}{instructions,instrumentation,memory}/*.{js,jsx,ts,tsx,mjs,cjs,mts,cts}", "{,agent/,agents/*/,agents/*/agent/}sandbox/sandbox.{js,jsx,ts,tsx,mjs,cjs,mts,cts}", "{,agent/,agents/*/,agents/*/agent/}sandbox/workspace/**/*.{js,jsx,ts,tsx,mjs,cjs,mts,cts}", "{,agent/,agents/*/,agents/*/agent/}{channels,connections,hooks,skills,tools,schedules}/**/*.{js,jsx,ts,tsx,mjs,cjs,mts,cts}", "{,agent/,agents/*/,agents/*/agent/}subagents/*.{js,jsx,ts,tsx,mjs,cjs,mts,cts}", "{,agent/,agents/*/,agents/*/agent/}+(subagents/*/|extensions/*/subagents/*/)subagents/*.{js,jsx,ts,tsx,mjs,cjs,mts,cts}", "{,agent/,agents/*/,agents/*/agent/}+(subagents/*/|extensions/*/subagents/*/){agent,instructions,memory,sandbox}.{js,jsx,ts,tsx,mjs,cjs,mts,cts}", "{,agent/,agents/*/,agents/*/agent/}+(subagents/*/|extensions/*/subagents/*/){instructions,memory}/*.{js,jsx,ts,tsx,mjs,cjs,mts,cts}", "{,agent/,agents/*/,agents/*/agent/}+(subagents/*/|extensions/*/subagents/*/)sandbox/sandbox.{js,jsx,ts,tsx,mjs,cjs,mts,cts}", "{,agent/,agents/*/,agents/*/agent/}+(subagents/*/|extensions/*/subagents/*/)sandbox/workspace/**/*.{js,jsx,ts,tsx,mjs,cjs,mts,cts}", "{,agent/,agents/*/,agents/*/agent/}+(subagents/*/|extensions/*/subagents/*/){connections,hooks,skills,tools}/**/*.{js,jsx,ts,tsx,mjs,cjs,mts,cts}", "{{,agent/,agents/*/,agents/*/agent/},{,agent/,agents/*/,agents/*/agent/}+(subagents/*/|extensions/*/subagents/*/)}extensions/*.{js,jsx,ts,tsx,mjs,cjs,mts,cts}", "{{,agent/,agents/*/,agents/*/agent/},{,agent/,agents/*/,agents/*/agent/}+(subagents/*/|extensions/*/subagents/*/)}extensions/*/{extension,instructions}.{js,jsx,ts,tsx,mjs,cjs,mts,cts}", "{{,agent/,agents/*/,agents/*/agent/},{,agent/,agents/*/,agents/*/agent/}+(subagents/*/|extensions/*/subagents/*/)}extensions/*/instructions/*.{js,jsx,ts,tsx,mjs,cjs,mts,cts}", "{{,agent/,agents/*/,agents/*/agent/},{,agent/,agents/*/,agents/*/agent/}+(subagents/*/|extensions/*/subagents/*/)}extensions/*/{channels,connections,hooks,skills,tools,schedules}/**/*.{js,jsx,ts,tsx,mjs,cjs,mts,cts}", "{{,agent/,agents/*/,agents/*/agent/},{,agent/,agents/*/,agents/*/agent/}+(subagents/*/|extensions/*/subagents/*/)}extensions/*/subagents/*.{js,jsx,ts,tsx,mjs,cjs,mts,cts}"],
        ..TOOL
    },
    Tool {
        name: "execa",
        packages: &["execa"],
        ..TOOL
    },
    Tool {
        name: "expo",
        packages: &["expo"],
        config: apps::EXPO_CONFIG,
        ..TOOL
    },
    Tool {
        name: "expo-router",
        packages: &["expo-router"],
        config: apps::EXPO_CONFIG,
        production: &["{,src/}app/**/*.{js,jsx,ts,tsx}"],
        ..TOOL
    },
    Tool {
        name: "expressive-code",
        packages: &["astro-expressive-code", "rehype-expressive-code", "@astrojs/starlight"],
        entry: &["ec.config.{js,mjs,cjs,ts}"],
        ..TOOL
    },
    Tool {
        name: "filesystem-routing",
        packages: &["filesystem-routing"],
        config: &[vite::CONFIG],
        production: &["src/routes/**/*.{js,jsx,ts,tsx,tsrx}"],
        ..TOOL
    },
    Tool {
        name: "flue",
        packages: &["@flue/runtime"],
        config: &["flue.config.{ts,mts,mjs,js,cjs,cts}"],
        production: &[
            "{.flue/,src/,}{app,db,cloudflare}.{ts,mts,js,mjs}",
            "{.flue/,src/,}{agent,agents/*,agents/*/agent}.{ts,mts,js,mjs}",
        ],
        ..TOOL
    },
    Tool {
        name: "fumadocs",
        packages: &["fumadocs-core", "fumadocs-mdx", "fumadocs-ui"],
        entry: &["source.config.{js,ts,mjs}", "content/**/*.mdx"],
        ..TOOL
    },
    Tool {
        name: "gatsby",
        packages: &["gatsby", "gatsby-cli"],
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
        ..TOOL
    },
    Tool {
        name: "git-hooks",
        packages: &["git-hooks"],
        is_root_only: true,
        config: &[".githooks/*/{!(*.*),*.sh}"],
        entry: &[".githooks/*/*.?(c|m)[jt]s"],
        ..TOOL
    },
    // See https://docs.github.com/en/actions/reference/workflows-and-actions/metadata-syntax.
    Tool {
        name: "github-action",
        packages: &["@actions/core"],
        config: &["action.{yml,yaml}"],
        project: &["!dist/**", "!build/**"],
        ..TOOL
    },
    Tool {
        name: "github-actions",
        is_root_only: true,
        config: &[
        ".github/workflows/*.{yml,yaml}",
        ".github/**/action.{yml,yaml}",
    ],
        ..TOOL
    },
    Tool {
        name: "graphql-codegen",
        packages: &["@graphql-codegen/*", "graphql-config"],
        key: Some("codegen"),
        config: &[
        "package.json",
        "{codegen,.codegenrc}.{json,yml,yaml,js,ts}",
        "codegen.config.js",
    ],
        ..TOOL
    },
    // See https://the-guild.dev/graphql/config/docs/user/usage.
    Tool {
        name: "graphql-config",
        packages: &["@graphql-codegen/*", "graphql-config"],
        key: Some("graphql"),
        config: &[
        "package.json",
        ".graphqlrc{,.json,.yml,.yaml,.toml,.js,.ts}",
        "graphql.config.{json,yml,yaml,toml,js,cjs,ts}",
    ],
        ..TOOL
    },
    Tool {
        name: "hardhat",
        packages: &["hardhat"],
        config: &["hardhat.config.{js,cjs,mjs,ts,cts,mts}"],
        entry: &["test/**/*.{js,cjs,mjs,ts,cts,mts}"],
        ..TOOL
    },
    Tool {
        name: "husky",
        packages: &["husky"],
        is_root_only: true,
        config: &[
        ".husky/{prepare-commit-msg,commit-msg}",
        ".husky/pre-{applypatch,commit,merge-commit,push,rebase,receive}",
        ".husky/post-{checkout,commit,merge,rewrite}",
        "package.json",
    ],
        ..TOOL
    },
    Tool {
        name: "i18next-parser",
        packages: &["i18next-parser"],
        entry: &["i18next-parser.config.{js,mjs,json,ts,yaml,yml}"],
        ..TOOL
    },
    Tool {
        name: "jasmine",
        packages: &["jasmine"],
        config: &["spec/support/jasmine.{json,jsonc,js,cjs,mjs}"],
        entry: &["spec/**/*[sS]pec.{js,mjs}", "spec/helpers/**/*.{js,mjs}"],
        ..TOOL
    },
    Tool {
        name: "jest",
        packages: &["jest"],
        config: &[jest::CONFIG, "package.json"],
        entry: jest::ENTRY,
        ..TOOL
    },
    Tool {
        name: "karma",
        packages: &["karma"],
        config: &["karma.conf.{js,ts}", ".config/karma.conf.{js,ts}"],
        ..TOOL
    },
    Tool {
        name: "knex",
        packages: &["knex"],
        config: &["knexfile.{js,cjs,mjs,ts,cts,mts}"],
        ..TOOL
    },
    Tool {
        name: "kysely-codegen",
        packages: &["kysely-codegen"],
        entry: &[".kysely-codegenrc.{js,ts,cjs}", ".config/kysely-codegenrc.{js,ts,cjs}", "kysely-codegen.config.{js,ts,cjs}"],
        ..TOOL
    },
    Tool {
        name: "ladle",
        packages: &["@ladle/react"],
        config: &[".ladle/config.{mjs,js,ts}"],
        entry: &[testing::LADLE_PROVIDER, testing::LADLE_STORIES],
        project: &[".ladle/**/*.{js,jsx,ts,tsx}"],
        ..TOOL
    },
    // See https://lefthook.dev/configuration.
    Tool {
        name: "lefthook",
        packages: git_hooks::LEFTHOOK_NAMES,
        config: &["{,.,.config/}lefthook{,-local}.{yml,yaml,json,jsonc,toml}"],
        ..TOOL
    },
    Tool {
        name: "lingui",
        packages: &["@lingui/cli"],
        entry: &["lingui.config.{js,cjs,ts,mjs}", ".linguirc.{js,ts}"],
        ..TOOL
    },
    Tool {
        name: "lint-staged",
        packages: &["lint-staged"],
        config: &[
        "package.{json,yaml,yml}",
        ".lintstagedrc",
        ".lintstagedrc.{json,yaml,yml,mjs,mts,js,ts,cjs,cts}",
        "lint-staged.config.{mjs,mts,js,ts,cjs,cts}",
    ],
        ..TOOL
    },
    Tool {
        name: "linthtml",
        packages: &["@linthtml/linthtml"],
        key: Some("linthtmlConfig"),
        config: &["package.json", cosmiconfig!("linthtml")],
        ..TOOL
    },
    Tool {
        name: "lockfile-lint",
        packages: &["lockfile-lint"],
        entry: &["package.json", ".lockfile-lintrc", ".config/lockfile-lintrc", ".lockfile-lintrc.{json,yaml,yml,js,ts,cjs,mjs,toml}", "lockfile-lint.config.{js,ts,cjs,mjs}", ".config/lockfile-lintrc.{json,yaml,yml,js,ts,cjs,mjs,toml}"],
        ..TOOL
    },
    Tool {
        name: "lost-pixel",
        packages: &["lost-pixel"],
        entry: &["lostpixel.config.{js,ts}"],
        ..TOOL
    },
    Tool {
        name: "lunaria",
        packages: &["@lunariajs/core", "@lunariajs/starlight"],
        config: &["lunaria.config.json"],
        ..TOOL
    },
    Tool {
        name: "maestro",
        config: &[".maestro/**/*.{yaml,yml}"],
        ..TOOL
    },
    Tool {
        name: "markdownlint",
        packages: &["markdownlint-cli", "markdownlint-cli2"],
        config: &[
        ".markdownlint-cli2.{jsonc,yaml,cjs,mjs}",
        ".markdownlint.{json,jsonc,yaml,yml,cjs,mjs}",
    ],
        ..TOOL
    },
    Tool {
        name: "mastra",
        packages: &["mastra"],
        production: &["src/mastra/index.{js,ts}", "src/mastra/{storage,observability,logger,server,studio}.{js,ts,mjs,mts}", "src/mastra/workflows/*.{js,ts}", "src/mastra/{,agents/*/}tools/**/*.{js,ts}", "src/mastra/agents/*/*(subagents/*/){config,instructions,memory,workspace}.{js,ts}", "src/mastra/agents/*/*(subagents/*/){tools,scorers,skills,processors/input,processors/output}/*.{js,ts}", "src/mastra/agents/*/*(subagents/*/)schedules/**/*.{js,ts}", "!src/mastra/**/*.{test,spec}.{js,ts}", "!src/mastra/**/__tests__/**"],
        ..TOOL
    },
    Tool {
        name: "mcp",
        is_root_only: true,
        config: programs::MCP_CONFIG,
        ..TOOL
    },
    Tool {
        name: "mdxlint",
        packages: &["mdxlint"],
        config: &[
        ".mdxlintrc",
        ".mdxlintrc.{json,js,cjs,mjs,yml,yaml}",
        "package.json",
    ],
        ..TOOL
    },
    Tool {
        name: "metro",
        packages: &["metro", "@react-native/metro-config", "expo"],
        config: &[
        "metro.config.{js,cjs,mjs,ts,cts,mts,json}",
        ".config/metro.{js,cjs,mjs,ts,cts,mts,json}",
        "package.json",
    ],
        production: &["src/**/*.{ios,android,windows,web,native,default}.{js,jsx,json,ts,tsx}"],
        ..TOOL
    },
    Tool {
        name: "mikro-orm",
        packages: &["@mikro-orm/*"],
        config: &[
        "{,src/}mikro-orm.config.{ts,js}",
        "{dist,build}/mikro-orm.config.js",
        "package.json",
    ],
        ..TOOL
    },
    Tool {
        name: "mise",
        is_root_only: true,
        config: &[
        "{mise,.mise}{,.*}.toml",
        "{mise,.mise}/config{,.*}.toml",
        ".config/mise{,.*}.toml",
        ".config/mise/config{,.*}.toml",
        ".config/mise/mise{,.local}.toml",
        "{mise,.mise,.config/mise}/conf.d/[!.]*.toml",
    ],
        ..TOOL
    },
    Tool {
        name: "mocha",
        packages: &["mocha"],
        config: &[".mocharc.{js,cjs,mjs,json,jsonc,yml,yaml}", "package.json"],
        entry: &["**/test/*.{js,cjs,mjs}"],
        ..TOOL
    },
    Tool {
        name: "moonrepo",
        packages: &["@moonrepo/cli"],
        is_root_only: true,
        config: &["moon.yml", ".moon/tasks.yml", ".moon/tasks/*.yml"],
        ..TOOL
    },
    Tool {
        name: "msw",
        packages: &["msw"],
        config: &["package.json"],
        entry: &["mockServiceWorker.js"],
        ..TOOL
    },
    Tool {
        name: "nano-spawn",
        packages: &["nano-spawn"],
        ..TOOL
    },
    Tool {
        name: "nano-staged",
        packages: &["nano-staged"],
        config: &[
        "package.json",
        "{.,}nano-staged.{js,cjs,mjs,json}",
        ".nanostagedrc",
    ],
        ..TOOL
    },
    Tool {
        name: "nest",
        packages: &["@nestjs/*"],
        config: &["{nest-cli,.nestcli,.nest-cli,nest}.json"],
        ..TOOL
    },
    Tool {
        name: "netlify",
        packages: &["netlify-cli", "@netlify/*"],
        config: &["netlify.toml"],
        production: &[
        "netlify/functions/{*,*/index}.{js,mjs,cjs,ts,tsx,mts,cts}",
        "netlify/edge-functions/{*,*/index}.{js,jsx,mjs,mts,ts,tsx}",
        "netlify/server/index.{js,mjs,ts,mts}",
    ],
        ..TOOL
    },
    Tool {
        name: "next",
        packages: &["next"],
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
        ..TOOL
    },
    Tool {
        name: "next-intl",
        packages: &["next-intl"],
        production: &["{src/,}i18n/request.{js,jsx,ts,tsx}"],
        ..TOOL
    },
    Tool {
        name: "next-mdx",
        packages: &["@next/mdx"],
        config: &["next.config.{js,ts,cjs,mjs,mts}"],
        production: &[web::MDX_COMPONENTS],
        ..TOOL
    },
    Tool {
        name: "nitro",
        packages: &["nitropack", "nitro"],
        config: &["nitro.config.{js,cjs,mjs,ts,cts,mts}"],
        production: &[
        "server.{js,mjs,ts}",
        "api/**/*.ts",
        "routes/**/*.ts",
        "middleware/**/*.ts",
        "plugins/**/*.ts",
        ".nitro/types/*.d.ts",
    ],
        ..TOOL
    },
    Tool {
        name: "node",
        entry: &["server.js"],
        ..TOOL
    },
    Tool {
        name: "node-modules-inspector",
        packages: &["node-modules-inspector"],
        config: &["node-modules-inspector.config", "node-modules-inspector.config.{json,ts,mts,cts,js,mjs,cjs}"],
        ..TOOL
    },
    Tool {
        name: "nodemon",
        packages: &["nodemon"],
        key: Some("nodemonConfig"),
        config: &["nodemon.json", "package.json"],
        ..TOOL
    },
    Tool {
        name: "npm-package-json-lint",
        packages: &["npm-package-json-lint"],
        key: Some("npmpackagejsonlint"),
        config: &["package.json", cosmiconfig!("npmpackagejsonlint")],
        ..TOOL
    },
    Tool {
        name: "nuxt",
        packages: &["nuxt", "nuxt-nightly"],
        config: &["nuxt.config.{js,cjs,mjs,ts,cts,mts}"],
        entry: web::NUXT_ENTRY,
        production: &[
        "app.{vue,jsx,tsx}",
        "error.{vue,jsx,tsx}",
        "router.options.ts",
        "{layouts,pages}/**/*.{vue,jsx,tsx}",
        "{middleware,plugins}/{*,*/index}.{js,mjs,cjs,jsx,ts,mts,cts,tsx}",
        web::NUXT_MODULES,
        "server/{api,middleware,plugins,routes,tasks}/**/*.ts",
    ],
        ..TOOL
    },
    Tool {
        name: "nuxtjs-i18n",
        packages: &["@nuxtjs/i18n"],
        entry: &["i18n.config.{js,mjs,ts}", "i18n/i18n.config.{js,mjs,ts}"],
        ..TOOL
    },
    Tool {
        name: "nx",
        packages: &["nx", "@nrwl/*", "@nx/*"],
        config: &[
        "nx.json",
        "project.json",
        "{apps,libs}/**/project.json",
        "package.json",
    ],
        ..TOOL
    },
    Tool {
        name: "nyc",
        packages: &["nyc"],
        config: &[
        ".nycrc",
        ".nycrc.{json,yml,yaml}",
        "nyc.config.{js,cjs,mjs}",
        "package.json",
    ],
        ..TOOL
    },
    Tool {
        name: "oclif",
        packages: &["oclif", "@oclif/core"],
        config: &["package.json"],
        production: &["{,src/}commands/**/*.{js,mjs,cjs,jsx,ts,tsx,mts,cts}"],
        ..TOOL
    },
    Tool {
        name: "openapi-ts",
        packages: &["@hey-api/openapi-ts"],
        entry: &["package.json", ".openapi-tsrc", ".config/openapi-tsrc", ".openapi-tsrc.{json,jsonc,json5,yaml,yml,js,ts,mjs,cjs,mts,cts,toml}", "openapi-ts.config.{js,ts,mjs,cjs,mts,cts}", ".config/openapi-tsrc.{json,jsonc,json5,yaml,yml,js,ts,mjs,cjs,mts,cts,toml}"],
        ..TOOL
    },
    // It's enabled by its part of `package.json`.
    Tool {
        name: "openclaw",
        config: &["package.json", "openclaw.plugin.json"],
        ..TOOL
    },
    Tool {
        name: "orval",
        packages: &["orval"],
        config: &["orval.config.{js,mjs,ts,mts}"],
        ..TOOL
    },
    // See https://github.com/oss-serverless/osls.
    Tool {
        name: "osls",
        packages: &["osls"],
        config: &["serverless.{js,cjs,mjs,ts,cts,mts,yml,yaml}"],
        ..TOOL
    },
    Tool {
        name: "oxfmt",
        packages: &["oxfmt"],
        entry: &["**/.oxfmtrc.json", "**/.oxfmtrc.jsonc", "**/oxfmt.config.{ts,mts}"],
        ..TOOL
    },
    // See https://oxc.rs/docs/guide/usage/linter/config.html.
    Tool {
        name: "oxlint",
        packages: &["oxlint", "vite-plus"],
        config: &[".oxlintrc.{json,jsonc}", "oxlint.config.{ts,mts}"],
        ..TOOL
    },
    Tool {
        name: "panda-css",
        packages: &["@pandacss/dev"],
        config: &["panda.config.{ts,js,mjs,cjs,mts,cts}"],
        ..TOOL
    },
    Tool {
        name: "parcel",
        packages: &["parcel", "@parcel/core"],
        config: &[".parcelrc"],
        ..TOOL
    },
    Tool {
        name: "payload",
        packages: &["payload"],
        config: &["{,src/}payload.config.{js,ts}"],
        project: &["!{,src/}migrations/**", "!{,src/}payload-types.ts"],
        ..TOOL
    },
    Tool {
        name: "pino",
        packages: &["pino"],
        ..TOOL
    },
    Tool {
        name: "playwright",
        packages: &["@playwright/test"],
        config: &["playwright.config.{js,cjs,mjs,ts,cts,mts}"],
        entry: &["**/*.@(spec|test).?(c|m)[jt]s?(x)"],
        ..TOOL
    },
    Tool {
        name: "playwright-ct",
        packages: &["@playwright/experimental-ct-*"],
        config: &["playwright-ct.config.{js,ts}"],
        entry: &["**/*.@(spec|test).?(c|m)[jt]s?(x)", testing::CT_PAGE],
        ..TOOL
    },
    Tool {
        name: "playwright-test",
        packages: &["playwright-test"],
        ..TOOL
    },
    Tool {
        name: "plop",
        packages: &["plop"],
        entry: &["plopfile.{cjs,mjs,js,ts}"],
        ..TOOL
    },
    Tool {
        name: "pm2",
        packages: &["pm2"],
        config: &["{pm2,ecosystem}.config.{json,js,cjs,mjs}"],
        ..TOOL
    },
    Tool {
        name: "pnpm",
        is_root_only: true,
        config: &["package.json", "pnpm-workspace.yaml", ".pnpmfile.{cjs,mjs}"],
        ..TOOL
    },
    Tool {
        name: "postcss",
        packages: &["postcss", "postcss-cli", "next", "@tailwindcss/postcss"],
        config: &[
        "package.json",
        "postcss.config.json",
        ".postcssrc",
        ".postcssrc.{json,ts,js,cjs,mjs,mts,cts,yaml,yml}",
        "postcss.config.{ts,js,cjs,mjs,mts,cts}",
    ],
        ..TOOL
    },
    Tool {
        name: "pre-commit",
        packages: git_hooks::PRE_COMMIT_NAMES,
        is_root_only: true,
        ..TOOL
    },
    Tool {
        name: "preconstruct",
        packages: &["@preconstruct/cli"],
        config: &["package.json"],
        ..TOOL
    },
    Tool {
        name: "prettier",
        packages: &["prettier"],
        config: &[
        ".prettierrc",
        ".prettierrc.{json,js,cjs,mjs,ts,cts,mts,yml,yaml,toml,json5}",
        "prettier.config.{js,cjs,mjs,ts,cts,mts}",
        "package.{json,yaml}",
    ],
        ..TOOL
    },
    Tool {
        name: "prisma",
        packages: &["prisma", "@prisma/*"],
        config: &[
        "prisma.config.{js,ts,mjs,cjs,mts,cts}",
        ".config/prisma.{js,ts,mjs,cjs,mts,cts}",
        "package.json",
    ],
        entry: codegen::PRISMA_SCHEMAS,
        ..TOOL
    },
    Tool {
        name: "purgecss",
        packages: &["purgecss", "@fullhuman/postcss-purgecss"],
        entry: &["purgecss.config.js"],
        ..TOOL
    },
    Tool {
        name: "quasar",
        packages: &["@quasar/app", "@quasar/app-vite", "@quasar/app-webpack"],
        config: &["quasar.config.{js,cjs,mjs,ts}", "quasar.conf.js"],
        production: &[
        "src/App.vue",
        "src/{router,stores,store}/index.{js,ts}",
        "src-pwa/{register-service-worker,register-sw,custom-service-worker,sw/custom-sw}.{js,ts}",
        "src-electron/electron-{main,preload}.{js,ts}",
        "src-ssr/{server,middlewares/*}.{js,ts}",
        "src-bex/**/*.{js,ts}",
    ],
        ..TOOL
    },
    Tool {
        name: "qwik",
        packages: &["@builder.io/qwik", "@qwik.dev/core"],
        entry: &["src/entry.dev.tsx"],
        production: &[
        "src/root.tsx",
        "src/entry.*.tsx",
        "src/routes/**/*.{tsx,ts,md,mdx}",
    ],
        ..TOOL
    },
    Tool {
        name: "railway",
        packages: &["railway"],
        config: &[".railway/railway.ts"],
        ..TOOL
    },
    Tool {
        name: "raycast",
        packages: &["@raycast/api"],
        ..TOOL
    },
    Tool {
        name: "react-cosmos",
        packages: &["react-cosmos"],
        config: &["cosmos.config.json"],
        entry: &[
        "**/*.fixture.{js,jsx,ts,tsx,md,mdx}",
        "__fixtures__/**/*.{js,jsx,ts,tsx,md,mdx}",
        "**/fixture.{js,jsx,ts,tsx,md,mdx}",
        "**/cosmos.decorator.{jsx,tsx}",
    ],
        ..TOOL
    },
    Tool {
        name: "react-email",
        packages: &["react-email"],
        entry: &["emails/**/*.tsx"],
        ..TOOL
    },
    Tool {
        name: "react-native",
        packages: &["react-native"],
        config: &["react-native.config.{js,cjs,mjs,ts}"],
        ..TOOL
    },
    Tool {
        name: "react-router",
        packages: &["@react-router/dev"],
        config: &[
        "react-router.config.{js,jsx,ts,tsx,mjs,mts}",
        "vite.config.{js,mjs,ts,cjs,mts,cts}",
    ],
        ..TOOL
    },
    Tool {
        name: "relay",
        packages: &[
        "vite-plugin-relay",
        "@swc/plugin-relay",
        "babel-plugin-relay",
    ],
        config: &["package.json", "relay.config.{json,js}"],
        ..TOOL
    },
    Tool {
        name: "release-it",
        packages: &["release-it"],
        config: &[
        ".release-it.{json,jsonc,json5,js,mjs,cjs,ts,mts,cts,yml,yaml,toml}",
        "package.json",
    ],
        ..TOOL
    },
    Tool {
        name: "remark",
        packages: &["remark-cli"],
        key: Some("remarkConfig"),
        config: &[
        "package.json",
        ".remarkrc",
        ".remarkrc.{json,js,cjs,mjs,yml,yaml}",
    ],
        ..TOOL
    },
    Tool {
        name: "remix",
        packages: &["@remix-run/dev"],
        entry: &["remix.config.{js,cjs,mjs}", "remix.init/index.js"],
        production: &["app/root.{js,jsx,ts,tsx}", "app/entry.{client,server}.{js,jsx,ts,tsx}", "app/routes/**/*.{js,jsx,ts,tsx}", "server.{js,ts}"],
        ..TOOL
    },
    Tool {
        name: "remotion",
        packages: &["remotion", "@remotion/cli"],
        config: &["remotion.config.{ts,js}"],
        production: &["{,src/}remotion/index.{ts,tsx,js,mjs}"],
        ..TOOL
    },
    Tool {
        name: "rolldown",
        packages: &["rolldown"],
        config: &["rolldown.config.{js,cjs,mjs,ts,cts,mts}"],
        ..TOOL
    },
    Tool {
        name: "rollup",
        packages: &["rollup"],
        config: &["rollup.config.{js,cjs,mjs,ts}"],
        ..TOOL
    },
    Tool {
        name: "rsbuild",
        packages: &["@rsbuild/core"],
        config: &["rsbuild*.config.{mjs,ts,js,cjs,mts,cts}"],
        ..TOOL
    },
    Tool {
        name: "rslib",
        packages: &["@rslib/core"],
        config: &["rslib*.config.{mjs,ts,js,cjs,mts,cts}"],
        ..TOOL
    },
    Tool {
        name: "rslint",
        packages: &["@rslint/core"],
        entry: &["rslint.config.{js,mjs,ts,mts}"],
        ..TOOL
    },
    Tool {
        name: "rspack",
        packages: &["@rspack/core"],
        config: &["rspack.config*.{js,ts,mjs,mts,cjs,cts}"],
        ..TOOL
    },
    Tool {
        name: "rspress",
        packages: &["@rspress/core", "rspress"],
        config: &["rspress.config.{js,ts,mjs,mts,cjs,cts}"],
        production: &[
        "docs/**/*.{js,jsx,ts,tsx}",
        "!docs/**/_[^_]*",
        "!docs/public/**",
        "!docs/**/*.d.ts",
        "theme/index.{js,jsx,ts,tsx,mjs}",
    ],
        ..TOOL
    },
    Tool {
        name: "rstest",
        packages: &["@rstest/core"],
        config: &["rstest.config.{js,cjs,mjs,ts,cts,mts}"],
        entry: &[testing::RSTEST_TESTS, testing::RSTEST_MOCKS],
        ..TOOL
    },
    Tool {
        name: "sanity",
        packages: &["sanity"],
        config: &["sanity.cli.{ts,js}"],
        entry: &["sanity.blueprint.{ts,js,json}"],
        production: &["sanity.config.{js,jsx,ts,tsx}"],
        ..TOOL
    },
    // See https://semantic-release.gitbook.io/semantic-release/usage/configuration.
    Tool {
        name: "semantic-release",
        packages: &["semantic-release"],
        is_root_only: true,
        key: Some("release"),
        config: &["package.json", cosmiconfig!("release")],
        ..TOOL
    },
    Tool {
        name: "sentry",
        packages: &["@sentry/*"],
        production: &["sentry.{client,server,edge}.config.{js,ts}"],
        ..TOOL
    },
    // See https://www.serverless.com/framework/docs/providers/aws/guide/serverless.yml.
    Tool {
        name: "serverless-framework",
        packages: &["serverless"],
        config: &["serverless.{js,cjs,mjs,ts,cts,mts,yml,yaml}"],
        ..TOOL
    },
    Tool {
        name: "simple-git-hooks",
        packages: &["simple-git-hooks"],
        config: &["{.,}simple-git-hooks.{js,cjs,mjs,json}", "package.json"],
        ..TOOL
    },
    Tool {
        name: "size-limit",
        packages: &["size-limit"],
        entry: &[
        ".size-limit",
        ".size-limit.{json,ts,js,cjs,mjs,mts,cts}",
        "size-limit.config.{ts,js,cjs,mjs,mts,cts}",
    ],
        ..TOOL
    },
    Tool {
        name: "solidjs-vite-plugin",
        packages: &["@solidjs/vite-plugin"],
        config: &[vite::CONFIG],
        production: &[vite::SOLID[0].1, vite::SOLID[1].1, vite::SOLID[2].1, vite::SOLID[3].1, vite::SOLID[4].1],
        ..TOOL
    },
    Tool {
        name: "sst",
        packages: &["sst"],
        config: &["sst.config.ts"],
        ..TOOL
    },
    Tool {
        name: "starlight",
        packages: &["@astrojs/starlight"],
        config: &["astro.config.{js,cjs,mjs,ts,mts}"],
        ..TOOL
    },
    Tool {
        name: "steiger",
        packages: &["steiger"],
        entry: &[".steigerrc", ".config/steigerrc", ".steigerrc.{json,yaml,yml,js,ts,cjs,mjs}", "steiger.config.{js,ts,cjs,mjs}", ".config/steigerrc.{json,yaml,yml,js,ts,cjs,mjs}"],
        ..TOOL
    },
    Tool {
        name: "stencil",
        packages: &["@stencil/core"],
        config: &["stencil.config.{ts,js}"],
        entry: &[programs::STENCIL_TESTS],
        production: &["src/**/*.tsx"],
        ..TOOL
    },
    Tool {
        name: "storybook",
        packages: &["storybook", "@storybook/*", "@nrwl/storybook"],
        config: &[
        ".{storybook,rnstorybook}/main.{js,jsx,ts,tsx,mjs,mts,cjs,cts}",
        ".{storybook,rnstorybook}/test-runner.{js,ts,mts}",
    ],
        entry: &[
        ".{storybook,rnstorybook}/{manager,preview}.{js,jsx,ts,tsx,mjs,mts,cjs,cts}",
        ".{storybook,rnstorybook}/{index,vitest.setup}.{js,jsx,ts,tsx}",
        testing::STORIES,
    ],
        project: &[".{storybook,rnstorybook}/**/*.{js,jsx,ts,tsx,mjs,mts,cjs,cts}"],
        ..TOOL
    },
    Tool {
        name: "stryker",
        packages: &["@stryker-mutator/core"],
        config: &["?(.)stryker.{conf,config}.{js,mjs,cjs,json}"],
        ..TOOL
    },
    Tool {
        name: "stylelint",
        packages: &["stylelint"],
        config: &["package.json", cosmiconfig!("stylelint")],
        ..TOOL
    },
    Tool {
        name: "supabase",
        packages: &["supabase", "@supabase/supabase-js"],
        config: &["supabase/config.toml"],
        production: &["supabase/functions/[a-zA-Z]*/index.ts"],
        ..TOOL
    },
    Tool {
        name: "svelte",
        packages: &["svelte"],
        entry: &["svelte.config.js", "vite.config.{js,mjs,ts,cjs,mts,cts}"],
        ..TOOL
    },
    Tool {
        name: "sveltekit",
        packages: &["@sveltejs/kit"],
        config: &["svelte.config.js", "vite.config.{js,mjs,ts,cjs,mts,cts}"],
        production: &[
        "src/routes/**/+{page,server,page.server,error,layout,layout.server}{,@*}.{js,ts,svelte}",
        "src/hooks{,.server,.client}.{js,ts}",
        "src/params/*.{js,ts}",
        "src/service-worker{,/index}.{js,ts}",
        "src/instrumentation.server.{js,ts}",
    ],
        ..TOOL
    },
    Tool {
        name: "svgo",
        packages: &["svgo", "@svgr/plugin-svgo"],
        entry: &["svgo.config.{js,cjs,mjs}"],
        ..TOOL
    },
    Tool {
        name: "svgr",
        packages: &["@svgr/cli", "@svgr/core"],
        config: &[
        "package.json",
        ".svgrrc",
        ".config/svgrrc",
        ".svgrrc.{json,yaml,yml,js,ts,cjs,mjs}",
        "svgr.config.{js,ts,cjs,mjs}",
        ".config/svgrrc.{json,yaml,yml,js,ts,cjs,mjs}",
    ],
        ..TOOL
    },
    Tool {
        name: "swc",
        packages: &["@swc/core"],
        config: &[".swcrc"],
        ..TOOL
    },
    Tool {
        name: "syncpack",
        packages: &["syncpack"],
        entry: &["package.json", ".syncpackrc", ".config/syncpackrc", ".syncpackrc.{json,yaml,yml,js,ts,cjs,mjs}", "syncpack.config.{js,ts,cjs,mjs}", ".config/syncpackrc.{json,yaml,yml,js,ts,cjs,mjs}"],
        ..TOOL
    },
    Tool {
        name: "tailwind",
        packages: &["tailwindcss", "@tailwindcss/vite", "@tailwindcss/webpack", "@tailwindcss/postcss", "@tailwindcss/cli"],
        entry: &["tailwind.config.{js,cjs,mjs,ts,cts,mts}"],
        ..TOOL
    },
    Tool {
        name: "tanstack-router",
        packages: &[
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
        production: &[web::ROUTE_TREE, web::START_ENTRIES],
        ..TOOL
    },
    Tool {
        name: "taskfile",
        is_root_only: true,
        config: tasks::TASKFILES,
        ..TOOL
    },
    Tool {
        name: "tauri",
        packages: &["@tauri-apps/cli"],
        config: &[
        "{,src-tauri/}tauri.conf.{json,json5}",
        "src-tauri/tauri.{macos,linux,windows,android,ios}.conf.{json,json5}",
        "src-tauri/Tauri{,.macos,.linux,.windows,.android,.ios}.toml",
    ],
        ..TOOL
    },
    Tool {
        name: "temporal",
        packages: &["@temporalio/worker"],
        production: &["src/workflows{,/index}.{js,cjs,mjs,ts,cts,mts}"],
        ..TOOL
    },
    Tool {
        name: "textlint",
        packages: &["textlint"],
        config: &[
        "package.json",
        ".textlintrc",
        ".textlintrc.{json,yaml,yml,js,cjs}",
    ],
        ..TOOL
    },
    Tool {
        name: "travis",
        is_root_only: true,
        config: &[".travis.yml"],
        ..TOOL
    },
    Tool {
        name: "trigger-dev",
        packages: &["@trigger.dev/sdk"],
        config: &["trigger.config.{js,cjs,mjs,ts,cts,mts}"],
        production: &[
        "**/trigger/**/*.{ts,tsx,mts,cts,js,jsx,mjs,cjs}",
        deploy::TRIGGER_TESTS,
    ],
        ..TOOL
    },
    Tool {
        name: "ts-node",
        packages: &["ts-node"],
        ..TOOL
    },
    Tool {
        name: "tsd",
        packages: &["tsd"],
        config: &["package.json"],
        entry: &["*.test-d.{ts,tsx}", "test-d/**/*.test-d.{ts,tsx}"],
        ..TOOL
    },
    Tool {
        name: "tsdown",
        packages: &["tsdown"],
        config: &["tsdown.config.{ts,mts,cts,js,mjs,cjs,json}", "package.json"],
        ..TOOL
    },
    Tool {
        name: "tsup",
        packages: &["tsup"],
        config: &["tsup.config.{js,ts,cjs,mjs,cts,mts,json}", "package.json"],
        ..TOOL
    },
    Tool {
        name: "tsx",
        packages: &["tsx"],
        ..TOOL
    },
    Tool {
        name: "turbo",
        packages: &["turbo", "@turbo/gen"],
        entry: &["turbo/generators/config.{ts,js,cjs,mts,mjs}"],
        ..TOOL
    },
    Tool {
        name: "typedoc",
        packages: &["typedoc"],
        key: Some("typedocOptions"),
        config: &[
        "{,.config/}typedoc{,.config}.{js,cjs,mjs,json,jsonc}",
        "package.json",
        "tsconfig.json",
    ],
        ..TOOL
    },
    Tool {
        name: "typescript",
        packages: &[
        "typescript",
        "@typescript/native",
        "@typescript/native-preview",
    ],
        config: &["tsconfig.json"],
        ..TOOL
    },
    // Reads the same configuration.
    Tool {
        name: "tsrs",
        packages: &["tsrs"],
        config: &["tsconfig.json"],
        ..TOOL
    },
    // The part of `package.json` for a content mapper of TypeScript.
    Tool {
        name: "typescript-content-mapper",
        key: Some("typescript.contentMapper"),
        config: &["package.json"],
        ..TOOL
    },
    Tool {
        name: "unbuild",
        packages: &["unbuild"],
        config: &["build.config.{js,cjs,mjs,ts,mts,cts,json}"],
        ..TOOL
    },
    Tool {
        name: "unocss",
        packages: &["unocss"],
        entry: &[
        "{uno,unocss}.config",
        "{uno,unocss}.config.{json,ts,mts,cts,js,mjs,cjs}",
    ],
        ..TOOL
    },
    Tool {
        name: "unplugin-auto-import",
        packages: &["unplugin-auto-import"],
        ..TOOL
    },
    Tool {
        name: "unplugin-icons",
        packages: &["unplugin-icons"],
        ..TOOL
    },
    Tool {
        name: "unplugin-vue-components",
        packages: &["unplugin-vue-components"],
        ..TOOL
    },
    Tool {
        name: "unplugin-vue-i18n",
        packages: &["@intlify/unplugin-vue-i18n"],
        ..TOOL
    },
    Tool {
        name: "unplugin-vue-markdown",
        packages: &["unplugin-vue-markdown"],
        ..TOOL
    },
    Tool {
        name: "unplugin-vue-router",
        packages: &["unplugin-vue-router"],
        production: &["src/pages/**/*.{vue,md}"],
        ..TOOL
    },
    Tool {
        name: "varlock",
        packages: &["varlock"],
        config: &["package.json", ".env*"],
        ..TOOL
    },
    Tool {
        name: "vercel",
        packages: &["@vercel/config", "@vercel/node", "vercel"],
        config: &["vercel.{json,toml,js,mjs,cjs,ts,mts}"],
        production: &[deploy::API[0], deploy::API[1], deploy::API[2], deploy::API[3], deploy::MIDDLEWARE],
        ..TOOL
    },
    Tool {
        name: "vercel-og",
        packages: &["next", "@vercel/og"],
        production: &["{src/,}pages/api/og.{jsx,tsx}", "{src/,}app/api/og/route.{jsx,tsx}"],
        ..TOOL
    },
    Tool {
        name: "vike",
        packages: &["vike"],
        production: &["{pages,renderer}/**/+*.{js,jsx,ts,tsx,vue,react,solid}", "*/{pages,renderer}/**/+*.{js,jsx,ts,tsx,vue,react,solid}"],
        ..TOOL
    },
    Tool {
        name: "vite",
        packages: &[
        "vite",
        "vitest",
        "vite-plus",
        "laravel-vite-plugin",
        "vite-plugin-pages",
        "vite-plugin-pwa",
        "vite-plugin-vue-layouts",
        "vite-plugin-vue-layouts-next",
        "vite-plugin-vue-meta-layouts",
        "@solidjs/vite-plugin",
    ],
        config: &[vite::CONFIG],
        ..TOOL
    },
    Tool {
        name: "vite-plugin-pwa",
        packages: &["@vite-pwa/nuxt"],
        config: &["nuxt.config.{js,cjs,mjs,ts,cts,mts}"],
        ..TOOL
    },
    Tool {
        name: "vite-plus",
        packages: &["vite-plus"],
        entry: &["vite.config.{js,mjs,ts,cjs,mts,cts}"],
        ..TOOL
    },
    Tool {
        name: "vite-pwa-assets-generator",
        packages: &["@vite-pwa/assets-generator"],
        entry: &["pwa-assets.config.{js,cjs,mjs,ts,cts,mts}"],
        ..TOOL
    },
    Tool {
        name: "vitepress",
        packages: &["vitepress"],
        entry: &[web::VITEPRESS_FILES[0], web::VITEPRESS_FILES[1], web::VITEPRESS_FILES[2], r"**/*\[*\]*.paths.{js,ts,mjs,mts}", r"**/*\[*\]*/**/*.paths.{js,ts,mjs,mts}"],
        ..TOOL
    },
    Tool {
        name: "vitest",
        packages: &["vitest", "vite-plus"],
        config: &[
        "vitest.config.{js,mjs,ts,cjs,mts,cts}",
        "vitest.{workspace,projects}.{js,mjs,ts,cjs,mts,cts,json}",
    ],
        entry: &[vite::TESTS, vite::MOCKS],
        ..TOOL
    },
    Tool {
        name: "vue",
        packages: &["vue"],
        config: &["vue.config.{js,cjs,mjs,ts}"],
        ..TOOL
    },
    Tool {
        name: "web-test-runner",
        packages: &["@web/test-runner"],
        config: &["web-test-runner.config.{js,cjs,mjs}"],
        ..TOOL
    },
    Tool {
        name: "webdriver-io",
        packages: &["@wdio/cli"],
        config: &["wdio.conf.{js,cjs,mjs,ts,cts,mts}"],
        ..TOOL
    },
    Tool {
        name: "webpack",
        packages: &["webpack", "webpack-cli"],
        config: &["webpack.config.{js,ts,mjs,cjs,mts,cts}"],
        ..TOOL
    },
    Tool {
        name: "wireit",
        packages: &["wireit"],
        config: &["package.json"],
        ..TOOL
    },
    Tool {
        name: "wrangler",
        packages: &["wrangler"],
        config: &["wrangler.{json,jsonc,toml}"],
        production: &["functions/**/*.{js,jsx,mjs,ts,tsx}"],
        ..TOOL
    },
    Tool {
        name: "wxt",
        packages: &["wxt"],
        config: &["wxt.config.{js,cjs,mjs,ts,cts,mts}"],
        production: &["entrypoints/{*,*/index}.*", "app.config.ts"],
        ..TOOL
    },
    Tool {
        name: "xo",
        packages: &["xo"],
        config: &[
        "package.json",
        ".xo-config",
        ".xo-config.{js,cjs,json}",
        "xo.config.{js,cjs,mjs,ts,cts,mts}",
    ],
        ..TOOL
    },
    Tool {
        name: "yarn",
        is_root_only: true,
        config: &[".yarnrc.yml", "yarn.config.cjs"],
        ..TOOL
    },
    Tool {
        name: "yorkie",
        packages: &["yorkie"],
        key: Some("gitHooks"),
        config: &["package.json"],
        ..TOOL
    },
    Tool {
        name: "zx",
        packages: &["zx"],
        ..TOOL
    },
];
