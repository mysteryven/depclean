// Compares the native scanner with the live Babel path, file by file.
//
//   npm run parity             parity-cases.js, the fixtures, node_modules and
//                              fetched bench projects
//   npm run parity -- <dir>... other directories
//
// For each file the scanner has to report the same specifiers in the same
// order, or hand the file over to Babel. Reporting anything for a file that
// Babel rejects is a mismatch too. No file is skipped.
require('@babel/register');
const fs = require('fs');
const os = require('os');
const path = require('path');
const { defaultOptions, availableParsers } = require('../src/constants');
const getNodes = require('../src/utils/parser');
const { clearContent } = require('../src/utils/file');
const createScanner = require('../src/utils/scanner');
const { cases, vueCases } = require('./parity-cases');

const root = path.resolve(__dirname, '..');
const { detectors } = defaultOptions;

function* walk(dir) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const file = path.join(dir, entry.name);
    if (entry.isDirectory() && entry.name !== '.git') yield* walk(file);
    else if (entry.isFile() && /\.([cm]?[jt]s|[jt]sx|vue)$/.test(file)) yield file;
  }
}

function getParser(file) {
  if (file.endsWith('.vue')) return availableParsers.vue;
  return /\.([cm]?ts|tsx)$/.test(file) ? availableParsers.typescript : availableParsers.jsx;
}

async function babel(file, parser, deps) {
  const nodes = getNodes(await parser(file));
  const found = nodes.flatMap((node) =>
    detectors.flatMap((detector) => {
      try {
        return detector(node, deps);
      } catch (error) {
        return [];
      }
    }),
  );
  // Upstream goes on to call string methods on these.
  if (!found.every((value) => typeof value === 'string')) throw new TypeError('not a string');
  return [...new Set(found)];
}

async function compare(files, getName) {
  // Declare some types, so `import type` takes both branches.
  const deps = ['@types/react', '@types/node', '@types/estree', '@types/vscode'];
  const scan = createScanner(deps, detectors);
  const count = { same: 0, fallback: 0, needless: 0, mismatch: 0 };

  for (const file of files) {
    const parser = getParser(file);
    const actual = await scan(file, parser);
    const expected = await babel(file, parser, deps).catch((error) => error);
    clearContent();

    if (actual === null) {
      count.fallback += 1;
      if (!(expected instanceof Error)) {
        count.needless += 1;
        if (process.env.VERBOSE) console.log(`fallback ${getName(file)}`);
      }
    } else if (expected instanceof Error || JSON.stringify(actual) !== JSON.stringify(expected)) {
      count.mismatch += 1;
      console.log(`MISMATCH ${getName(file)}`);
      console.log(`  babel:  ${expected instanceof Error ? expected.message : JSON.stringify(expected)}`);
      console.log(`  native: ${JSON.stringify(actual)}`);
    } else {
      count.same += 1;
    }
  }

  console.log(
    `${count.same} same, ${count.mismatch} mismatched, ${count.fallback} left to Babel ` +
      `(${count.needless} of them valid)`,
  );
  if (count.mismatch) process.exitCode = 1;
}

async function compareCases() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'depclean-parity-'));
  try {
    const names = new Map();
    const add = (code, extension) => {
      const file = path.join(dir, `${names.size}.${extension}`);
      fs.writeFileSync(file, code);
      names.set(file, `${extension}: ${JSON.stringify(code).slice(0, 120)}`);
    };
    cases.forEach((code) => ['js', 'ts'].forEach((extension) => add(code, extension)));
    vueCases.forEach((code) => add(code, 'vue'));
    await compare(names.keys(), (file) => names.get(file));
  } finally {
    fs.rmSync(dir, { recursive: true });
  }
}

async function main() {
  const args = process.argv.slice(2);
  if (!args.length) await compareCases();
  const dirs = args.length
    ? args
    : ['test', 'node_modules', '.bench'].map((dir) => path.join(root, dir)).filter(fs.existsSync);
  await compare(
    dirs.flatMap((dir) => [...walk(path.resolve(dir))]),
    (file) => path.relative(root, file),
  );
}

main();
