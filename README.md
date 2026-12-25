<h1 align="center">🧼 DepClean</h1>

A Rust version of [depcheck], built on [oxc]. It finds unused and missing dependencies, and aims to be a drop-in replacement: the options, the output and the exit codes are the same.

[depcheck] is a really awesome tool, you definitely should check it out first!

> [!NOTE]
> The version on npm is still the first prototype. What is described here is on the `main` branch and not released yet.

## Quick Start

```sh
npx depclean@latest
```

![CleanShot 2024-08-15 at 09 12 14@2x](https://github.com/user-attachments/assets/cbc59b9c-c247-4cb7-98d3-88e49a572c14)


## Installation

```sh
npm install depclean  
pnpm install depclean
```

## Usage

```sh
depclean [DIRECTORY] [OPTIONS]
```

`depclean --help` lists the options. They can also be set in `.depcheckrc` or under `depcheck` in `package.json`, as in depcheck.

It reads JavaScript, JSX, TypeScript, Vue, Svelte, CoffeeScript, Sass, GraphQL, `tsconfig.json` and Storybook files.

## Compatibility

| compared with | on | result |
| --- | --- | --- |
| [depcheck] 1.4.7 | its own 841 tests for the CLI and the detectors | all pass |
| [Knip] 6.58.0 | unused dependencies in its 594 plugin fixtures | same result in 441 |

In those fixtures, depclean reports 188 dependencies as unused that Knip doesn't, and Knip reports 70 that depclean doesn't. Unused files and exports, which Knip also finds, aren't supported yet.

## Differences from depcheck

- It doesn't run configuration files such as `.eslintrc.js`, but works out their value from the code. It may miss packages in a configuration that is computed.
- It also counts a declared package as used if a configuration file, script, CI workflow or style names it, whatever the tool, or if a workspace of the project uses it. `--specials` turns this off.
- Custom parsers and detectors written in JavaScript aren't supported.
- It accepts valid TypeScript that depcheck reports as invalid, such as `<a>b` in a `.ts` file. If a file can't be parsed, such as one with Flow syntax that oxc doesn't support, dependencies it seems to import still count as used, but missing ones aren't reported.

## Development

```sh
# We use just: https://github.com/casey/just
git submodule update --init   # Knip, for its tests and fixtures
(cd packages/depclean && npm ci --ignore-scripts)   # depcheck, the reference

just build
just test jest   # one of depcheck's suites against the binary
just verify      # everything
```

## Credits

- [depcheck]
- [oxc]

## LICENSE

[MIT](./LICENSE)

[oxc]: https://github.com/oxc-project/oxc
[depcheck]: https://github.com/depcheck/depcheck
[knip]: https://knip.dev
