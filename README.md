<h1 align="center">🧼 DepClean</h1>

<p align="center">
  <a href="https://www.npmjs.com/package/depclean"><img src="https://img.shields.io/npm/dm/depclean" alt="npm downloads"></a>
</p>

Finds packages in your `package.json` that your JavaScript or TypeScript project doesn't use. Fast, and without configuration.

<p align="center">
  <img src="./assets/example.svg" width="640" alt="npx depclean prints: Unused dependencies (1), moment, package.json:7:6. Remove them: npm uninstall moment.">
</p>

Here nothing uses `moment`, which is in line 7 of `package.json`.

## Usage

Install your packages first, then run it in the directory of your project:

```sh
npx depclean          # or: npx depclean ./app
```

**In CI**, add it to your project with `npm install --save-dev depclean`, and run it after the installation. The step fails if something is unused, and GitHub marks the lines in the pull request:

```yaml
- run: npm ci
- run: npx depclean
```

**In a monorepo**, run it at the root. It checks each workspace.

**To keep a package** that is reported, add it to `package.json`. If it is in use, please [open an issue](https://github.com/mysteryven/depclean/issues) too:

```json
{ "depclean": { "ignoreDependencies": ["moment"] } }
```

### Options

Choose what to look for with `--include`:

```sh
npx depclean --include unlisted   # packages that are imported, but not in package.json
npx depclean --include files      # files that nothing imports
npx depclean --include exports    # exports that nothing imports
npx depclean --include all        # everything, also unused dependencies
```

The first three replace the search for unused dependencies. To have both, name both: `--include dependencies,files`.

Two more:

```sh
npx depclean --production         # leave out tests and tools
npx depclean --reporter json      # print JSON, for scripts
```

Coming from [depcheck] or [Knip]? Their configuration files and main options work here too.

## What counts as used

A package is used if code imports it, or if a script, a configuration file, a style or another package needs it.

If an unused package runs code whenever it is installed, there is a warning, because many malicious packages work like this. depclean doesn't know which ones are malicious, though.

## Limits

- It can be wrong. Look at the list before you remove something: it only reports, and never changes a file.
- Optional peer dependencies of a package in use count as used, so some unused ones stay hidden.
- Configuration in JavaScript is read, but never run.
- In Vue, Svelte, Astro and MDX files, only the names of packages count.
- The tests run on macOS, Linux and Windows, but only on macOS it was also tried with large projects.

## Performance

| Project | depclean | Knip | depcheck |
| --- | ---: | ---: | ---: |
| [express](https://github.com/expressjs/express) | 0.03 s | 0.44 s | 0.96 s |
| [three.js](https://github.com/mrdoob/three.js) | 0.32 s | 1.18 s | 15.72 s |
| [vscode](https://github.com/microsoft/vscode) | 0.91 s | 2.38 s | 34.96 s |

The time to look for unused dependencies on an Apple M1 Pro, without installed packages. `npm run bench` in `packages/reference` measures it.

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
