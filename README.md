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

## Limits

- It can be wrong. Look at the list before you remove something: it only reports, and never changes a file.
- Optional peer dependencies of a package in use count as used, so some unused ones stay hidden.
- Configuration in JavaScript is read, but never run.
- In Vue, Svelte, Astro and MDX files, only the names of packages count.
- This version is only tested on macOS, not on Linux or Windows.

## Compatibility

<!-- compat -->
| Test cases of | passed | failed | out of scope | not applicable | pass rate |
| --- | ---: | ---: | ---: | ---: | ---: |
| [depcheck](https://github.com/depcheck/depcheck) 1.4.7 | 841 | 0 | 0 | 0 | 100.0% |
| [Knip](https://knip.dev) 6.58.0 | 1049 | 131 | 309 | 626 | 88.8% |
<!-- /compat -->

[COMPATIBILITY.md](./COMPATIBILITY.md) lists every test case. For Knip, the goal is what it does by default and with `--production`. Out of scope are its other options, and languages such as Vue and Svelte, where only the names of packages count.

## Credits

- [depcheck], which this started as a port of. Its test suite is in `packages/reference`.
- [Knip], which following the imports is a port of, and whose test cases this is checked against
- [oxc], which parses the code

See [CONTRIBUTING.md](./CONTRIBUTING.md) to work on it.

## LICENSE

[MIT](./LICENSE)

[oxc]: https://github.com/oxc-project/oxc
[depcheck]: https://github.com/depcheck/depcheck
[knip]: https://knip.dev
