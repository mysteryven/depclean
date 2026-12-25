<h1 align="center">🧼 DepClean</h1>

Finds unused and missing dependencies in JavaScript and TypeScript projects, fast. Written in Rust on top of [oxc].

It is a drop-in replacement for [depcheck]: the options, the output and the exit codes are the same. It also knows how current tools name packages in their configuration, and is on its way to cover what [Knip] does.

## Installation

```sh
cargo install --locked --git https://github.com/mysteryven/depclean   # needs Rust 1.97
```

The `depclean` package on npm is an early prototype, and doesn't have what is described here yet.

## Usage

```sh
depclean [DIRECTORY] [OPTIONS]
```

`depclean --help` lists the options. They can also be set in `.depcheckrc` or under `depcheck` in `package.json`, as in depcheck.

It reads JavaScript, JSX, TypeScript, Vue, Svelte, CoffeeScript, Sass, GraphQL, `tsconfig.json` and Storybook files.

### Unused files and exports

```sh
depclean --knip [--directory DIR] [--include files,exports,types] [--reporter json]
```

This finds dependencies, files, exports, types, enum members and namespace members that nothing uses, duplicate exports, imports of missing files, programs in `package.json` scripts that no package provides, unused entries of catalogs and of `imports` in `package.json`, and with `--cycles` files that import each other. It has the rules and the configuration of [Knip]. `--production` leaves out tests and tools, and with `--strict` workspaces also have to list what they use themselves. It also reads Vue, Svelte, Astro, MDX, Ember, Prisma, Sass, Less, Stylus and Tailwind CSS files when the project has a package for them. It is new: what Knip gets from its plugins isn't known yet, so it can report files, exports and dependencies that are in use. For unused dependencies, `depclean` without `--knip` knows more tools.

## Compatibility

<!-- compat -->
| Test cases of | passed | failed | out of scope | not applicable | pass rate |
| --- | ---: | ---: | ---: | ---: | ---: |
| [depcheck](https://github.com/depcheck/depcheck) 1.4.7 | 841 | 0 | 0 | 0 | 100.0% |
| [Knip](https://knip.dev) 6.58.0 | 399 | 874 | 225 | 578 | 31.3% |
<!-- /compat -->

[COMPATIBILITY.md](./COMPATIBILITY.md) lists every test case and whether it passes. The goal for Knip is what it does with its default configuration, or with `--production`; cases for its other options, such as `--fix`, are out of scope. Most of the ones that fail need Knip's plugins.

For single checks, depclean and Knip give the same result in this many of Knip's 428 other fixtures: 421 for unused exports, 422 for unresolved imports, 426 for circular dependencies, 428 for catalogs, 425 for subpaths, 425 for unlisted packages, 425 for unlisted binaries, 375 for unused dependencies and 376 for unused files. The last two need plugins, which `--knip` doesn't have yet.

For unused dependencies, `depclean` without `--knip` and Knip give the same result in 447 of Knip's 602 plugin fixtures. It reports 191 dependencies as unused that Knip doesn't, and Knip reports 70 that depclean doesn't.

## Differences from depcheck

- It doesn't run configuration files such as `.eslintrc.js`, but works out their value from the code. It may miss packages in a configuration that is computed.
- It also counts a declared package as used if a configuration file, script, CI workflow or style names it, whatever the tool, or if a workspace of the project uses it. `--specials` turns this off.
- Custom parsers and detectors written in JavaScript aren't supported.
- It accepts valid TypeScript that depcheck reports as invalid, such as `<a>b` in a `.ts` file. If a file can't be parsed, such as one with Flow syntax that oxc doesn't support, dependencies it seems to import still count as used, but missing ones aren't reported.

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
- [Knip], whose test cases and fixtures this is checked against
- [oxc], which parses the code

## LICENSE

[MIT](./LICENSE)

[oxc]: https://github.com/oxc-project/oxc
[depcheck]: https://github.com/depcheck/depcheck
[knip]: https://knip.dev
