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
import { existsSync, mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, relative, resolve } from 'node:path';
import cases from './compare-cases.js';

const root = resolve(import.meta.dirname, '..');
const BINARY = process.env.DEPCLEAN_BINARY ?? join(root, '../../target/release/depclean');
const REFERENCE = join(root, 'bin/depcheck.js');
// Finds its configuration files by its own name, which the reference doesn't have.
const RELEASED = join(root, 'node_modules/depcheck/bin/depcheck.js');

// The binary has more detectors than the reference.
const names = readdirSync(join(root, 'src/special')).map((file) => file.replace(/\.js$/, ''));
const SPECIALS = `--specials=${names}`;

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

// Compares the text output with that of the released depcheck, for options in
// configuration files and arguments.
async function compareConfigurations() {
  const dependencies = { a: '*', b: '*' };
  const projects = {
    rc: { '.depcheckrc': 'ignores: ["a"]\nskip-missing: true' },
    yml: { '.depcheckrc.yml': 'ignores: [a]\nskip-missing: true' },
    yaml: { '.depcheckrc.yaml': 'ignores: [a]\nskipMissing: true' },
    json: { '.depcheckrc.json': '{ "ignores": ["a"], "ignore-patterns": ["x.js"] }' },
    ignore: { '.depcheckignore': 'x.js' },
    manifest: { 'package.json': JSON.stringify({ dependencies, depcheck: { ignores: ['a'] } }) },
    above: { '../.depcheckrc': 'ignores: ["a"]' },
  };
  const argumentLists = [[], ['--ignores=b'], ['--ignores', '*,!b', '--skip-missing'], ['--oneline'], ['--ignore-path=none'], ['--skip-missing=false'], ['--config=other.json'], ['--parsers=*.none:jsx'], ['--detectors=none']];
  const base = mkdtempSync(join(tmpdir(), 'depclean-config-'));
  const text = (file, args, cwd) =>
    new Promise((done) => {
      execFile(file, args, { cwd }, (error, stdout, stderr) => done(JSON.stringify([error?.code ?? 0, stdout, stderr])));
    });
  let different = 0;
  try {
    for (const [name, files] of Object.entries(projects)) {
      const dir = join(base, name, 'project');
      const all = {
        'package.json': JSON.stringify({ dependencies }),
        'x.js': 'import "c"; import "a"',
        'other.json': '{ "ignores": ["c"] }',
        ...files,
      };
      for (const [file, content] of Object.entries(all)) {
        const path = join(dir, file);
        mkdirSync(dirname(path), { recursive: true });
        writeFileSync(path, content);
      }
      const results = argumentLists.map(async (args) => {
        const [expected, actual] = await Promise.all([
          text(process.execPath, [RELEASED, dir, ...args], dir),
          text(BINARY, [dir, ...args], dir),
        ]);
        if (expected === actual) return;
        different += 1;
        console.log(`configuration ${name} ${args.join(' ')}\n  - ${expected}\n  + ${actual}`);
      });
      await Promise.all(results);
    }
  } finally {
    rmSync(base, { recursive: true });
  }
  console.log(`configurations: ${Object.keys(projects).length * argumentLists.length - different} same, ${different} different`);
  return different;
}

const bench = join(root, '.bench');
const given = process.argv.slice(2).map((dir) => resolve(dir));
const dirs = given.length ? given : (existsSync(bench) ? readdirSync(bench) : []).map((name) => join(bench, name));
const projects = dirs.filter((dir) => existsSync(join(dir, 'package.json')));
const counts = await Promise.all(projects.map((dir) => compare(dir)));
if (!given.length) {
  await compareCases();
  counts.push(await compareConfigurations());
}
process.exitCode = counts.some(Boolean) ? 1 : 0;
