<h1 align="center">🧼 DepClean</h1>

<p align="center">
  <a href="https://www.npmjs.com/package/depclean"><img src="https://img.shields.io/npm/dm/depclean" alt="npm downloads"></a>
</p>

Finds unused and missing dependencies in JavaScript and TypeScript projects, and unused files and exports, fast. Written in Rust on top of [oxc].

It does the work of [depcheck] and [Knip] in one tool: it follows the imports of a project, and knows where scripts and configuration files name packages. A package is only unused if neither shows a use.

## Installation

```sh
cargo install --locked --git https://github.com/mysteryven/depclean   # needs Rust 1.97
```

The `depclean` package on npm is an early prototype, and doesn't have what is described here yet.

## Usage

```sh
depclean [--directory DIR] [--include files,exports,types] [--reporter json]
```

Without options, it reports dependencies of the project and its workspaces that nothing uses, packages that `package.json` doesn't list, and imports of files that don't exist. `--include` picks other checks, and `--include all` is for all of them: also files, exports, types, enum members and namespace members that nothing uses, duplicate exports, programs in scripts that no package provides, and unused entries of catalogs. `--production` leaves out tests and tools. `depclean --help` lists the options.

It reads the configuration of Knip, such as `knip.json`, but not every tool that Knip has a plugin for is known yet, so it can report files and exports that are in use.

It follows imports in JavaScript, TypeScript, Sass, Less, Stylus and Tailwind CSS. It knows where tools such as ESLint, Babel, Jest, Prettier and lint-staged have their configuration, and what that uses. It also finds the packages that `tsconfig.json` uses, and those that the types a package publishes need. In languages for components, such as Vue and Svelte, it only looks for the packages they name.

The options of depcheck, such as `--json` and `--ignores`, still work and give its report. So does a project with a configuration for depcheck, such as `.depcheckrc`, if there are no options.

## Compatibility

<!-- compat -->
| Test cases of | passed | failed | out of scope | not applicable | pass rate |
| --- | ---: | ---: | ---: | ---: | ---: |
| [depcheck](https://github.com/depcheck/depcheck) 1.4.7 | 841 | 0 | 0 | 0 | 100.0% |
| [Knip](https://knip.dev) 6.58.0 | 543 | 659 | 296 | 578 | 45.1% |
<!-- /compat -->

[COMPATIBILITY.md](./COMPATIBILITY.md) lists every test case and whether it passes. The goal for Knip is what it does with its default configuration, or with `--production`; cases for its other options, such as `--fix`, and for languages such as Vue and Svelte are out of scope. Most of the ones that fail are about tools that depclean doesn't know well yet.

For single checks, depclean and Knip give the same result in this many of Knip's 428 fixtures without plugins: 399 for unused dependencies, 387 for unused files, 424 for unresolved imports and 425 for unlisted packages. For unused dependencies, that is 459 of its 602 plugin fixtures.

depclean is more careful with unused dependencies on purpose: a package also counts as used if a configuration file, a style or a string in the code names it.

## Development

```sh
# We use just: https://github.com/casey/just
git submodule update --init   # Knip, for its tests and fixtures
(cd packages/depclean && npm ci --ignore-scripts)   # depcheck and Knip, the references

just build
just test jest   # one of depcheck's suites against the binary
just compat      # update COMPATIBILITY.md and the pass rates above
just verify      # everything
```

## Credits

- [depcheck], which this started as a port of. Its test suite is in `packages/depclean`.
- [Knip], which following the imports is a port of, and whose test cases this is checked against
- [oxc], which parses the code

## LICENSE

[MIT](./LICENSE)

[oxc]: https://github.com/oxc-project/oxc
[depcheck]: https://github.com/depcheck/depcheck
[knip]: https://knip.dev
