// Runs the test cases of depcheck and Knip against the binary, and writes which
// ones pass to COMPATIBILITY.md and the README.
//
//   npm run compat                writes the files
//   npm run compat -- --check     fails if they are out of date
import { execFile } from 'node:child_process';
import { cpSync, globSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { availableParallelism, tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { REASONS } from './knip/reasons.mjs';

const scripts = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(scripts, '../../..');
const knip = path.join(root, 'third_party/knip/packages/knip');
const versionOf = (dir) => JSON.parse(readFileSync(path.join(dir, 'package.json'), 'utf8')).version;

const run = (args, options) =>
  new Promise((resolve) => {
    // Failing tests make the process fail, which is fine.
    execFile(process.execPath, args, { maxBuffer: 1 << 30, ...options }, (error, stdout, stderr) => {
      resolve({ stdout, stderr });
    });
  });

async function depcheckCases() {
  const env = { ...process.env, MOCHA_REPORTER: 'json' };
  const { stdout, stderr } = await run([path.join(scripts, 'test-rust.js')], { env });
  const start = stdout.indexOf('{\n  "stats"');
  if (start < 0) throw new Error(`depcheck's tests didn't run: ${stderr}`);
  const { tests, pending } = JSON.parse(stdout.slice(start));
  const skipped = new Set(pending.map((test) => test.fullTitle));
  return tests.map((test) => ({
    file: path.relative(path.resolve(scripts, '..'), test.file),
    name: test.fullTitle,
    status: skipped.has(test.fullTitle) ? 'skipped' : Object.keys(test.err).length ? 'failed' : 'passed',
  }));
}

async function knipCases() {
  const files = globSync('test/**/*.test.ts', { cwd: knip }).sort();
  if (!files.length) throw new Error('Knip is missing: run `git submodule update --init`');
  // Some of the tests change their fixtures, so they get a copy.
  const temp = realpathSync(mkdtempSync(path.join(tmpdir(), 'depclean-compat-')));
  const copy = path.join(temp, 'packages/knip');
  // Without `verbatimSymlinks` the links lead back to the original.
  cpSync(knip, copy, { recursive: true, verbatimSymlinks: true });
  // Knip's repository has these installed, and some fixtures use their commands.
  // Nothing runs Prettier, so its name is enough.
  const installed = path.join(copy, 'node_modules');
  cpSync(path.join(scripts, '../node_modules/typescript'), path.join(installed, 'typescript'), { recursive: true });
  mkdirSync(path.join(installed, 'prettier'), { recursive: true });
  writeFileSync(path.join(installed, 'prettier/package.json'), '{ "name": "prettier", "bin": "prettier.js" }');
  const runs = path.join(temp, 'runs');
  writeFileSync(runs, '');
  // A helper of the tests looks for TypeScript, which Knip's sources come without.
  const NODE_PATH = path.resolve(scripts, '../node_modules');
  const env = { ...process.env, KNIP_DIR: copy, DEPCLEAN_RUNS: runs, NODE_PATH, NO_COLOR: '1' };
  try {
    const { stdout, stderr } = await run(
      [
        '--test',
        `--test-concurrency=${Math.max(1, availableParallelism() - 2)}`,
        '--test-timeout=60000',
        `--import=${pathToFileURL(path.join(scripts, 'knip/setup.mjs'))}`,
        `--test-reporter=${pathToFileURL(path.join(scripts, 'knip/reporter.mjs'))}`,
        ...files,
      ],
      { cwd: copy, env },
    );
    if (!stdout) throw new Error(`Knip's tests didn't run: ${stderr}`);
    const parse = (text) =>
      text
        .split('\n')
        .filter(Boolean)
        .map((line) => JSON.parse(line));
    const key = ({ file, name }) => `${path.relative(copy, path.resolve(copy, file))}\n${name}`;
    const started = parse(readFileSync(runs, 'utf8'));
    const usesBinary = new Set(started.filter((test) => test.runs).map(key));
    const isOutside = new Set(started.filter((test) => test.outside.length).map(key));
    const isInternal = new Set(started.filter((test) => test.replaces).map(key));
    return parse(stdout).map((test) => {
      const [file, name] = key(test).split('\n', 2);
      let status = test.passed ? 'passed' : 'failed';
      if (!test.passed && isOutside.has(key(test))) status = 'outside';
      if (test.passed && !usesBinary.has(key(test))) status = 'internal';
      if (isInternal.has(key(test))) status = 'internal';
      if (test.skipped) status = 'skipped';
      return { file, name, status };
    });
  } finally {
    rmSync(temp, { recursive: true });
  }
}

const count = (cases, status) => cases.filter((test) => test.status === status).length;
const percentage = (part, whole) => (whole ? `${(Math.floor((part / whole) * 1000) / 10).toFixed(1)}%` : '–');

function groupBy(cases, key) {
  const groups = new Map();
  for (const test of cases) groups.set(key(test), [...(groups.get(key(test)) ?? []), test]);
  return [...groups].sort(([a], [b]) => (a < b ? -1 : 1));
}

const HEADER = ['passed', 'failed', 'out of scope', 'not applicable', 'pass rate'];
const cells = (cases) => {
  const [passed, failed, outside] = ['passed', 'failed', 'outside'].map((status) => count(cases, status));
  const rest = cases.length - passed - failed - outside;
  return [passed, failed, outside, rest, percentage(passed, passed + failed)];
};
const table = (title, rows) =>
  [
    `| ${[title, ...HEADER].join(' | ')} |`,
    `| --- |${' ---: |'.repeat(HEADER.length)}`,
    ...rows.map(([name, cases]) => `| ${[name, ...cells(cases)].join(' | ')} |`),
  ].join('\n');

const reasonFor = new Map(Object.values(REASONS).flatMap(({ icon, files }) => files.map((file) => [file, icon])));

/** Failures by reason, with those that nobody looked at yet. */
function reasons(cases) {
  const failed = cases.filter((test) => test.status === 'failed');
  const stale = [...reasonFor.keys()].filter((file) => !failed.some((test) => test.file === file));
  if (stale.length) throw new Error(`These don't fail any more, so remove them from reasons.mjs: ${stale.join(', ')}`);
  const lines = Object.values(REASONS).map(({ icon, text }) => {
    const { length } = failed.filter((test) => reasonFor.get(test.file) === icon);
    return `- ❌${icon} ${length}: ${text}`;
  });
  const { length } = failed.filter((test) => !reasonFor.has(test.file));
  if (length) lines.push(`- ❌ ${length}: not looked at yet, or still to do`);
  return lines.join('\n');
}

const ICONS = { passed: '✅', failed: '❌', outside: '🚫', internal: '➖', skipped: '➖' };
const escape = (text) => text.replace(/\s+/g, ' ').replace(/[\\`*_[\]<>|~]/g, '\\$&');

function details(cases) {
  return groupBy(cases, (test) => test.file)
    .map(([file, tests]) => {
      const [passed, failed] = cells(tests);
      const sorted = tests.toSorted((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0));
      const lines = sorted.map((test) => `- ${ICONS[test.status]}${(test.status === 'failed' && reasonFor.get(file)) || ''} ${escape(test.name)}`);
      const icon = failed ? '❌' : passed ? '✅' : count(tests, 'outside') ? '🚫' : '➖';
      return `<details><summary>${icon} ${file}: ${passed} of ${passed + failed}</summary>\n\n${lines.join('\n')}\n\n</details>`;
    })
    .join('\n');
}

const [depcheck, knipTests] = await Promise.all([depcheckCases(), knipCases()]);
const summary = table('Test cases of', [
  [
    `[depcheck](https://github.com/depcheck/depcheck) ${versionOf(path.join(scripts, '../node_modules/depcheck'))}`,
    depcheck,
  ],
  [`[Knip](https://knip.dev) ${versionOf(knip)}`, knipTests],
]);

const report = `# Compatibility

Generated by \`just compat\`. Don't edit this file.

The unmodified test cases of depcheck and Knip, run against the \`depclean\` binary.

${summary}

- ✅ passed
- ❌ failed. The reasons for Knip are below. Failures count towards the pass rate, whatever the reason.
- 🚫 out of scope: depclean does what Knip does with its default configuration, or with \`--production\`. The case fails, and needs another option of Knip, such as \`--fix\`, \`--trace\` or \`--workspace\`, or its fixture has files in a language for components, such as Vue or Svelte. The lists are in \`packages/reference/scripts/knip/scope.mjs\`. It doesn't count towards the pass rate.
- ➖ not applicable: the case is skipped upstream, or only tests Knip's own functions: it passes without starting depclean, or it replaces a method of a class in Knip's source. It doesn't count towards the pass rate.

## depcheck

${details(depcheck)}

## Knip

Why cases fail:

${reasons(knipTests)}

${table(
  'Group',
  groupBy(knipTests, ({ file }) => (file.split('/').length > 2 ? file.split('/')[1] : 'other')),
)}

${details(knipTests)}
`;

const readmePath = path.join(root, 'README.md');
const readme = readFileSync(readmePath, 'utf8');
const MARKED = /(<!-- compat -->\n)[^]*?(\n<!-- \/compat -->)/;
if (!MARKED.test(readme)) throw new Error('README.md has no place for the table');
const outputs = {
  [readmePath]: readme.replace(MARKED, (_, start, end) => start + summary + end),
  [path.join(root, 'COMPATIBILITY.md')]: report,
};
console.log(summary);
for (const [file, content] of Object.entries(outputs)) {
  if (process.argv.includes('--check')) {
    let current = '';
    try {
      current = readFileSync(file, 'utf8');
    } catch {}
    if (current !== content) {
      console.error(`${path.basename(file)} is out of date: run \`just compat\``);
      process.exitCode = 1;
    }
  } else {
    writeFileSync(file, content);
  }
}
