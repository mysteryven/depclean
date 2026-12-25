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

This finds dependencies, files, exports, types, enum members and namespace members that nothing uses, duplicate exports, imports of missing files, unused entries of catalogs and of `imports` in `package.json`, and with `--cycles` files that import each other. It has the rules and the configuration of [Knip]. It is new: entry files that Knip gets from its plugins, scripts and compilers aren't known yet, so it can report files and exports that are in use.

## Compatibility

<!-- compat -->
| Test cases of | passed | failed | not applicable | pass rate |
| --- | ---: | ---: | ---: | ---: |
| [depcheck](https://github.com/depcheck/depcheck) 1.4.7 | 841 | 0 | 0 | 100.0% |
| [Knip](https://knip.dev) 6.58.0 | 33 | 1496 | 547 | 2.1% |
<!-- /compat -->

[COMPATIBILITY.md](./COMPATIBILITY.md) lists every test case and whether it passes. Most of Knip's fail because they check every type of issue at once, and depclean doesn't report all of them yet. It also doesn't have Knip's plugins.

For single checks, depclean and Knip give the same result in this many of Knip's 428 other fixtures: 418 for unused exports, 422 for unresolved imports, 426 for circular dependencies, 425 for catalogs, 425 for subpaths, 425 for unlisted packages, 361 for unused dependencies and 367 for unused files. The last two need `package.json` scripts and plugins, which `--knip` doesn't read yet.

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
