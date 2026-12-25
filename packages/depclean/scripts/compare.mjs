// Compares the Rust binary with the original depcheck implementation on whole
// projects: every list and every file path in the JSON output.
//
//   npm run build && npm run compare             compare-cases.js and the fetched
//                                                bench projects
//   npm run compare -- <dir>...                  other projects
//
// The order of files and the text of errors are not compared. depcheck rejects
// some valid TypeScript, such as `<a>b` in a `.ts` file. Files that only the
// reference rejects are counted separately, along with what is found in them.
import { execFile } from 'node:child_process';
import { existsSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, relative, resolve } from 'node:path';
import cases from './compare-cases.js';

const root = resolve(import.meta.dirname, '..');
const BINARY = process.env.DEPCLEAN_BINARY ?? join(root, '../../target/release/depclean');
const REFERENCE = join(root, 'bin/depcheck.js');
// The detectors ported so far.
const SPECIALS = '--specials=bin,eslint,gatsby,mocha';

const run = (file, args) =>
  new Promise((done, fail) => {
    execFile(file, args, { maxBuffer: 1 << 30 }, (error, stdout, stderr) => {
      try {
        done(JSON.parse(stdout));
      } catch {
        fail(new Error(`${file} ${args.join(' ')}\n${stderr || error}`));
      }
    });
  });

// One line per fact, so that differences are easy to read.
function flatten(report, dir, skipped, found) {
  const short = (path) => relative(dir, path);
  const rows = [];
  for (const section of ['dependencies', 'devDependencies']) {
    for (const name of report[section]) if (!found.has(name)) rows.push(`${section} ${name}`);
  }
  for (const section of ['missing', 'using']) {
    for (const [name, files] of Object.entries(report[section])) {
      for (const file of files) if (!skipped.has(file)) rows.push(`${section} ${name} <- ${short(file)}`);
    }
  }
  for (const section of ['invalidFiles', 'invalidDirs']) {
    for (const file of Object.keys(report[section])) if (!skipped.has(file)) rows.push(`${section} ${short(file)}`);
  }
  return new Set(rows);
}

async function compare(dir, name = relative(root, dir), describe = (row) => row) {
  const args = [dir, '--json', SPECIALS];
  let fixed;
  const [expected, actual] = await Promise.all([
    run(process.execPath, [REFERENCE, ...args]),
    run(BINARY, args),
  ]).then(([reference, subject]) => {
    const accepted = Object.keys(reference.invalidFiles).filter((file) => !(file in subject.invalidFiles));
    fixed = new Set(accepted);
    const uses = Object.entries(subject.using).filter(([, files]) => files.some((file) => fixed.has(file)));
    const found = new Set(uses.map(([name]) => name));
    return [reference, subject].map((report) => flatten(report, dir, fixed, found));
  });
  const missing = [...expected].filter((row) => !actual.has(row));
  const extra = [...actual].filter((row) => !expected.has(row));
  console.log(`${name}: ${expected.size - missing.length} same, ${missing.length} missing, ${extra.length} extra, ${fixed.size} files only the reference rejects`);
  for (const row of missing) console.log(`  - ${describe(row)}`);
  for (const row of extra) console.log(`  + ${describe(row)}`);
  return missing.length + extra.length;
}

// Puts every case in a file of its own, in one project. Differences don't fail
// the run: Babel knows experimental syntax that oxc doesn't, and the binary finds
// what it can in invalid files.
async function compareCases() {
  const dir = mkdtempSync(join(tmpdir(), 'depclean-compare-'));
  try {
    const codes = new Map();
    const add = (code, extension) => {
      const file = `${codes.size}.${extension}`;
      codes.set(file, code);
      writeFileSync(join(dir, file), code);
    };
    for (const code of cases.cases) ['js', 'ts'].forEach((extension) => add(code, extension));
    for (const code of cases.vueCases) add(code, 'vue');
    const names = ['a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', 'i', 'react', '@types/react', '@types/node'];
    const dependencies = Object.fromEntries(names.map((name) => [name, '*']));
    writeFileSync(join(dir, 'package.json'), JSON.stringify({ dependencies }));
    const describe = (row) => `${row}  ${JSON.stringify(codes.get(row.split(' ').at(-1)))?.slice(0, 150)}`;
    await compare(dir, 'edge cases', describe);
  } finally {
    rmSync(dir, { recursive: true });
  }
}

const bench = join(root, '.bench');
const given = process.argv.slice(2).map((dir) => resolve(dir));
const dirs = given.length ? given : (existsSync(bench) ? readdirSync(bench) : []).map((name) => join(bench, name));
const projects = dirs.filter((dir) => existsSync(join(dir, 'package.json')));
const counts = await Promise.all(projects.map((dir) => compare(dir)));
if (!given.length) await compareCases();
process.exitCode = counts.some(Boolean) ? 1 : 0;
