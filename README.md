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

## Differences from depcheck

- It doesn't run configuration files such as `.eslintrc.js`, but works out their value from the code. It may miss packages in a configuration that is computed.
- Custom parsers and detectors written in JavaScript aren't supported.
- It accepts valid TypeScript that depcheck reports as invalid, such as `<a>b` in a `.ts` file. If a file really is invalid, dependencies it seems to import still count as used.
- Of the detectors for configuration files, `bin`, `eslint`, `gatsby` and `mocha` are available. The others are being ported.

## Development

```sh
cargo build --release
cd packages/depclean # depcheck's own implementation and tests
npm ci --ignore-scripts
npm run test:rust    # depcheck's command line tests against the binary
npm run build && npm run compare # both implementations on whole projects
```

## Credits

- [depcheck]
- [oxc]

## LICENSE

[MIT](./LICENSE)

[oxc]: https://github.com/oxc-project/oxc
[depcheck]: https://github.com/depcheck/depcheck
