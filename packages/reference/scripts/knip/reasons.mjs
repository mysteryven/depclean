// Why test cases of Knip fail that depclean isn't going to pass. `just compat`
// fails if a file here has no failing test case any more.

const files = (group, names) => names.split(/\s+/).map((name) => `test/${group}/${name}.test.ts`);

export const REASONS = {
  named: {
    icon: '🔸',
    text: 'expects a report for a package or file that a script, a configuration file or other code names. For depclean that is a use, so that it gives fewer false alarms.',
    files: [
      ...files('compilers', 'less-packages scss-packages'),
      ...files('dependencies', 'binary-package-name binary-provider-collision definitely-typed'),
      ...files('imports', 'gitignored-generated'),
      ...files(
        'plugins',
        `angular angular2 angular3 angular4 capacitor-allowlist commitizen cspell gatsby jest-module-calls
        jest-module-name-mapper karma lint-staged markdownlint-cli2 mise mise-global-binaries mise-local-binaries
        mise-workspaces mocha-config-mjs moonrepo nano-staged next-turbopack-loaders nuxt-shared nx
        oxlint-runtime-disabled oxlint-runtime-replacement oxlint-runtime-vite-disabled oxlint-runtime-vite-excluded
        parcel prettier prisma railway remix semantic-release simple-git-hooks stryker tsgo vite-mpa
        vitest-coverage-flag vitest-npm-script vitest3 webpack webpack-entry-function webpack-entry-import yorkie`,
      ),
      ...files('resolution', 'path-aliases2'),
      ...files('tags-hints', 'configuration-hints'),
    ],
  },
  code: {
    icon: '🔹',
    text: 'needs to run JavaScript of the project, such as a compiler in the configuration, or a configuration file that throws. depclean only reads it.',
    files: [
      ...files('cli', 'cli-compilers cli-config cli-plugin-config-errors cli-preprocessor config-preprocessor'),
      ...files('compilers', 'on-demand promise-sync'),
      ...files('e2e', 'yarn-pnp'),
      ...files('plugin-config', 'load-error load-error-only resolve-config-error'),
      ...files('plugins', 'babel tailwind2 unbuild2 vite-html-compiler'),
      ...files('resolution', 'custom-compiler-source-map'),
    ],
  },
  knip: {
    icon: '▫️',
    text: "is about Knip itself: its help, the exact text of its reports, its functions, or options that are out of scope, in a way that the runner doesn't see.",
    files: [
      ...files(
        'cli',
        `cli cli-reporter-symbols-catalog cli-reporter-symbols-directory cli-reporter-symbols-pathlike
        cli-reporter-symbols-single-group cli-suppressions cli-suppressions-reporting cli-watch`,
      ),
      ...files('e2e', 'fix-tsc'),
      ...files('infra', 'gitignore-static-entry'),
      ...files('plugins', 'vite-plus'),
      ...files('tags-hints', 'configuration-hints-glob-key'),
      ...files('workspaces', 'cross-reference'),
    ],
  },
};
