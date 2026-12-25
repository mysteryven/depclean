<h1 align="center">🧼 DepClean</h1>

<p align="center">
  <a href="https://www.npmjs.com/package/depclean"><img src="https://img.shields.io/npm/dm/depclean" alt="npm downloads"></a>
</p>

Finds the dependencies that your JavaScript or TypeScript project doesn't use. Fast, and without configuration.

```console
$ depclean
Unused dependencies (1)
  left-pad  package.json:12:5

Unused devDependencies (1)
  sinon     package.json:31:5
```

It exits with 1 if it finds any, so in CI it only takes one line after installing your packages:

```yaml
- run: npm ci
- run: depclean
```

On GitHub, the lines of unused dependencies are marked in the pull request.

Workspaces work too. A package counts as used if code imports it, or if a script, a configuration file, a style or another package needs it.

## Installation

```sh
cargo install --locked --git https://github.com/mysteryven/depclean   # needs Rust 1.97
```

The `depclean` package on npm is still an early prototype without most of this.

## Keep a package

If a package is in use anyway, add it to `package.json`, and please [open an issue](https://github.com/mysteryven/depclean/issues):

```json
{ "depclean": { "ignoreDependencies": ["left-pad"] } }
```

## More checks

```sh
depclean --include unlisted     # imported, but not in package.json
depclean --include files        # files that nothing imports
depclean --include exports      # exports that nothing imports
depclean --include all
depclean --production           # without tests and tools
depclean --reporter json
```

Coming from [depcheck] or [Knip]? Their configuration files and the main options work here as well.

## Compatibility

<!-- compat -->
| Test cases of | passed | failed | out of scope | not applicable | pass rate |
| --- | ---: | ---: | ---: | ---: | ---: |
| [depcheck](https://github.com/depcheck/depcheck) 1.4.7 | 841 | 0 | 0 | 0 | 100.0% |
| [Knip](https://knip.dev) 6.58.0 | 1004 | 154 | 293 | 625 | 86.7% |
<!-- /compat -->

[COMPATIBILITY.md](./COMPATIBILITY.md) lists every test case. For Knip, the goal is what it does by default and with `--production`. Out of scope are its other options, and languages such as Vue and Svelte, where only the names of packages count.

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
