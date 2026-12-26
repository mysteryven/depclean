<h1 align="center">🧼 DepClean</h1>

<p align="center">
  <a href="https://www.npmjs.com/package/depclean"><img src="https://img.shields.io/npm/dm/depclean" alt="npm downloads"></a>
</p>

Finds packages that are in your `package.json`, but that your JavaScript or TypeScript project doesn't use, so that you can remove them. Fast, and without configuration.

For example, nothing in this project uses `moment` any more:

```js
// package.json
"dependencies": {
  "moment": "^2.30.1",
  "react": "^19.0.0"
}

// index.js, the only file
import React from "react";
```

Run it in the directory of the project:

```console
$ npx depclean
Unused dependencies (1)
  moment  package.json:7:6

Remove them:
  npm uninstall moment
```

This says that `moment` is unused, where it is (line 7 of `package.json`), and how to remove it, with npm, pnpm, Yarn or Bun.

In CI, add one line after installing your packages. The step fails if there are unused ones:

```yaml
- run: npm ci
- run: npx depclean
```

On GitHub, the lines of unused dependencies are marked in the pull request.

Workspaces work too. A package counts as used if code imports it, or if a script, a configuration file, a style or another package needs it.

If an unused package runs code whenever it is installed, the report warns about it. Many malicious packages work like this. It is not a virus scanner, though: it doesn't know which packages are malicious.

## Installation

```sh
npm install --save-dev depclean
```

Or try it once with `npx depclean`. There are binaries for macOS, Linux and Windows, and nothing to compile.

## Keep a package

If a package is in use anyway, add it to `package.json`, and please [open an issue](https://github.com/mysteryven/depclean/issues):

```json
{ "depclean": { "ignoreDependencies": ["moment"] } }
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
- The tests run on macOS, Linux and Windows, but only on macOS it was also tried with large projects.

## Compatibility

<!-- compat -->
| Test cases of | passed | failed | out of scope | not applicable | pass rate |
| --- | ---: | ---: | ---: | ---: | ---: |
| [depcheck](https://github.com/depcheck/depcheck) 1.4.7 | 841 | 0 | 0 | 0 | 100.0% |
| [Knip](https://knip.dev) 6.58.0 | 1054 | 126 | 309 | 626 | 89.3% |
<!-- /compat -->

[COMPATIBILITY.md](./COMPATIBILITY.md) lists every test case, and why the failed ones of Knip fail. For Knip, the goal is what it does by default and with `--production`. Out of scope are its other options, and languages such as Vue and Svelte, where only the names of packages count.

## Credits

- [depcheck], which this started as a port of. Its test suite is in `packages/reference`.
- [Knip], which following the imports is a port of, and whose test cases this is checked against
- [oxc], which parses the code

See [CONTRIBUTING.md](./CONTRIBUTING.md) to work on it.

## LICENSE

[MIT](./LICENSE), with parts [from others](./THIRD-PARTY-LICENSES)

[oxc]: https://github.com/oxc-project/oxc
[depcheck]: https://github.com/depcheck/depcheck
[knip]: https://knip.dev
