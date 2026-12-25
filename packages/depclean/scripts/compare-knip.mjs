// Compares the unused dependencies that depclean and Knip find.
//
//   npm i --prefix <dir> knip typescript @types/node
//   KNIP=<dir>/node_modules/knip/bin/knip.js npm run compare:knip [-- <dir>...]
//
// Without arguments this runs on the fixtures of Knip's plugins. `false` is a
// dependency only depclean reports, `missed` one that only Knip reports.
import { execFile } from 'node:child_process';
import { existsSync, readdirSync } from 'node:fs';
import { availableParallelism } from 'node:os';
import { join, relative, resolve } from 'node:path';

const repository = resolve(import.meta.dirname, '../../..');
const BINARY = process.env.DEPCLEAN_BINARY ?? join(repository, 'target/release/depclean');
const { KNIP } = process.env;
if (!KNIP) throw new Error('Set KNIP to the path of knip.js');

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
  const args = [KNIP, '--include=dependencies', '--reporter=json', '--no-exit-code', '--no-progress'];
  const result = await run(process.execPath, args, dir);
  if (result.error) return result;
  const own = result.report.issues.filter(({ file }) => file === 'package.json');
  const unused = own.flatMap((issue) => [...(issue.dependencies ?? []), ...(issue.devDependencies ?? [])]);
  return { unused: unused.map(({ name }) => name), time: result.time };
}

async function depclean(dir) {
  const result = await run(BINARY, [dir, '--json', '--skip-missing'], dir);
  if (result.error) return result;
  return { unused: [...result.report.dependencies, ...result.report.devDependencies], time: result.time };
}

const fixtures = join(repository, 'third_party/knip/packages/knip/fixtures/plugins');
const given = process.argv.slice(2).map((dir) => resolve(dir));
const all = given.length ? given : readdirSync(fixtures).map((name) => join(fixtures, name));
const dirs = all.filter((dir) => existsSync(join(dir, 'package.json')));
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
