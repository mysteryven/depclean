// Compares the unused dependencies or files that depclean and Knip find.
//
//   npm run compare:knip [-- <dir>...]
//   npm run compare:knip -- --files [<dir>...]
//
// Without directories this runs on Knip's fixtures: those of its plugins for
// dependencies, and the others for files. `false` is what only depclean reports,
// `missed` is what only Knip reports.
import { execFile } from 'node:child_process';
import { cpSync, existsSync, mkdtempSync, readdirSync, realpathSync, rmSync } from 'node:fs';
import { availableParallelism, tmpdir } from 'node:os';
import { join, relative, resolve } from 'node:path';

const repository = resolve(import.meta.dirname, '../../..');
const BINARY = process.env.DEPCLEAN_BINARY ?? join(repository, 'target/release/depclean');
const KNIP = resolve(import.meta.dirname, '../node_modules/knip/bin/knip.js');
const [flags, names] = [true, false].map((isFlag) =>
  process.argv.slice(2).filter((arg) => arg.startsWith('--') === isFlag),
);
const isFiles = flags.includes('--files');

const run = (file, args, cwd) =>
  new Promise((done) => {
    const options = { cwd, maxBuffer: 1 << 30, timeout: 60_000 };
    const start = performance.now();
    execFile(file, args, options, (error, stdout, stderr) => {
      try {
        done({ report: JSON.parse(stdout), time: performance.now() - start });
      } catch {
        done({ error: (stderr || String(error)).trim().split('\n')[0] });
      }
    });
  });

async function knip(dir) {
  const args = [
    KNIP,
    `--include=${isFiles ? 'files' : 'dependencies'}`,
    '--reporter=json',
    '--no-exit-code',
    '--no-progress',
  ];
  const result = await run(process.execPath, args, dir);
  if (result.error) return result;
  if (isFiles) {
    const unused = result.report.issues.filter(({ files }) => files.length);
    return { unused: unused.map(({ file }) => file), time: result.time };
  }
  const own = result.report.issues.filter(({ file }) => file === 'package.json');
  const unused = own.flatMap((issue) => [...(issue.dependencies ?? []), ...(issue.devDependencies ?? [])]);
  return { unused: unused.map(({ name }) => name), time: result.time };
}

async function depclean(dir) {
  if (isFiles) {
    const result = await run(BINARY, ['--knip', '--reporter=json'], dir);
    return { ...result, unused: result.report?.files };
  }
  const result = await run(BINARY, [dir, '--json', '--skip-missing'], dir);
  if (result.error) return result;
  return { unused: [...result.report.dependencies, ...result.report.devDependencies], time: result.time };
}

function findProjects(dir) {
  if (existsSync(join(dir, 'package.json'))) return [dir];
  const entries = readdirSync(dir, { withFileTypes: true });
  const below = entries.filter((entry) => entry.isDirectory() && !(isFiles && entry.name === 'plugins'));
  return below.flatMap((entry) => findProjects(join(dir, entry.name)));
}

const given = names.map((dir) => resolve(dir));
// A copy, because the configuration of some fixtures writes files.
const copy = realpathSync(mkdtempSync(join(tmpdir(), 'depclean-knip-')));
process.on('exit', () => rmSync(copy, { recursive: true, force: true }));
if (!given.length) cpSync(join(repository, 'third_party/knip/packages/knip/fixtures'), copy, { recursive: true });
const fixtures = join(copy, isFiles ? '' : 'plugins');
const dirs = given.length ? given : findProjects(fixtures);
const totals = { projects: 0, equal: 0, false: 0, missed: 0, failed: 0 };
const times = { knip: 0, depclean: 0 };

async function compare(dir) {
  const [theirs, ours] = [await knip(dir), await depclean(dir)];
  const name = given.length ? relative(process.cwd(), dir) : relative(fixtures, dir);
  if (theirs.error || ours.error) {
    totals.failed += 1;
    console.log(`${name} failed: ${theirs.error ? `knip: ${theirs.error}` : `depclean: ${ours.error}`}`);
    return;
  }
  const onlyOurs = ours.unused.filter((dep) => !theirs.unused.includes(dep));
  const onlyTheirs = theirs.unused.filter((dep) => !ours.unused.includes(dep));
  totals.projects += 1;
  totals.equal += onlyOurs.length + onlyTheirs.length ? 0 : 1;
  totals.false += onlyOurs.length;
  totals.missed += onlyTheirs.length;
  times.knip += theirs.time;
  times.depclean += ours.time;
  if (onlyOurs.length) console.log(`${name} false: ${onlyOurs.join(' ')}`);
  if (onlyTheirs.length) console.log(`${name} missed: ${onlyTheirs.join(' ')}`);
}

const queue = dirs.values();
await Promise.all(
  Array.from({ length: Math.max(1, availableParallelism() - 4) }, async () => {
    for (const dir of queue) await compare(dir);
  }),
);
console.log(JSON.stringify(totals), `knip ${Math.round(times.knip)} ms, depclean ${Math.round(times.depclean)} ms`);
