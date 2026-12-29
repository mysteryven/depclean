# Changelog

## 0.1.2

- The report has colors in terminals. `NO_COLOR` and `FORCE_COLOR` work.
- It is faster for projects with large files that have characters outside of ASCII: three.js takes 0.3 s instead of 1.4 s.
- The README says that `--include files`, `exports` and `unlisted` replace the search for unused dependencies. To have both, use `--include dependencies,files`.

## 0.1.1

- The report has the commands that remove the unused dependencies, for npm, pnpm, Yarn and Bun, also in workspaces.
- It warns about unused dependencies that run code whenever they are installed, with a script such as `postinstall`.

## 0.1.0

The first version that is meant to be used. It is a new program: the earlier ones were a prototype.

Run it in your project, without configuration. It exits with 1 if there are unused dependencies, so it can check them in CI:

```sh
npx depclean
```

### What it does

- Finds unused dependencies, also in each package of a monorepo with workspaces, and says where they are.
- Follows the imports of your code, and reads scripts, CI workflows and the configuration of common tools, such as Vite, webpack, Rspack, ESLint, Jest, Vitest, Babel, TypeScript, Next.js and Storybook.
- Reads configuration, but never runs it.
- Marks the lines of unused dependencies in pull requests on GitHub.
- Can also report unlisted dependencies, unused files and unused exports, with `--include`.
- Only looks at what production needs with `--production`.
- Accepts the configuration files and main options of [depcheck](https://github.com/depcheck/depcheck) and [Knip](https://knip.dev).

It passes all 841 test cases of depcheck, and 1,054 of the 1,180 of Knip that apply. [COMPATIBILITY.md](https://github.com/mysteryven/depclean/blob/main/COMPATIBILITY.md) says which ones fail, and why.

### Changes from 0.0.8

- The directory is an argument now: `depclean ./app` instead of `depclean --path=./app`.
- The report and the options are new. See `depclean --help`.

### Known limits

- It can be wrong, so look at the list before you remove something. It only reports, and never changes a file.
- Optional peer dependencies of a package in use count as used, so some unused ones stay hidden.
- In Vue, Svelte, Astro and MDX files, only the names of packages count.
- The tests run on macOS, Linux and Windows, but only on macOS it was also tried with large projects.
