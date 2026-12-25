// Times the Rust binary against depcheck 1.4.7 on pinned real-world projects and
// prints a Markdown table for the PR description.
//
//   cargo build --release
//   npm run bench            all projects
//   npm run bench -- express only the named ones
import { execFile, spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, renameSync, rmSync } from 'node:fs';
import { cpus } from 'node:os';
import { join, resolve } from 'node:path';
import { performance } from 'node:perf_hooks';
import { promisify } from 'node:util';

const run = promisify(execFile);
const root = resolve(import.meta.dirname, '..');
const cache = join(root, '.bench');

const PROJECTS = [
  { name: 'express', repo: 'expressjs/express', commit: 'cd7d4397c398a3f3ecadeaf9ef6ac1377bd414c4', runs: 5 },
  { name: 'Chart.js', repo: 'chartjs/Chart.js', commit: 'b5ee134effb0d1b28d48bf8c0146eff13f2fa3e5', runs: 5 },
  { name: 'element-plus docs', repo: 'element-plus/element-plus', commit: 'e15833238d36609eb9a2065103edc57bfb977969', subdir: 'docs', runs: 5 },
  { name: 'vscode', repo: 'microsoft/vscode', commit: 'f220831ea2d946c0dcb0f3eaa480eb435a2c1260', runs: 2 },
];

const BASELINE = join(root, 'node_modules/depcheck/bin/depcheck.js');
const SUBJECT = process.env.DEPCLEAN_BINARY ?? join(root, '../../target/release/depclean');
// The detectors ported so far, so that both sides do the same work.
const SPECIALS = '--specials=bin,eslint,gatsby,mocha';

async function fetchProject({ repo, commit, subdir = '' }) {
  const dir = join(cache, `${repo.split('/')[1]}-${commit.slice(0, 12)}`);
  if (existsSync(dir)) return join(dir, subdir);
  const partial = `${dir}.partial`;
  rmSync(partial, { recursive: true, force: true });
  mkdirSync(partial, { recursive: true });
  const git = (...args) => run('git', ['-C', partial, ...args]);
  await git('init', '-q');
  await git('fetch', '-q', '--depth=1', `https://github.com/${repo}.git`, commit);
  await git('checkout', '-q', 'FETCH_HEAD');
  renameSync(partial, dir);
  return join(dir, subdir);
}

function time(command, dir) {
  const start = performance.now();
  const { status, stdout, stderr } = spawnSync(command[0], [...command.slice(1), dir, '--json', SPECIALS], {
    encoding: 'utf8',
    maxBuffer: 1 << 30,
  });
  const elapsed = performance.now() - start;
  // 255 is depcheck's "issues found" exit code.
  if (status !== 0 && status !== 255) throw new Error(`${command.join(' ')} failed on ${dir}\n${stderr}`);
  JSON.parse(stdout); // a crash is also reported as 255, but prints no JSON
  return { elapsed, stdout };
}

const median = (values) => {
  const sorted = values.toSorted((a, b) => a - b);
  const mid = sorted.length >> 1;
  return sorted.length % 2 ? sorted[mid] : (sorted[mid - 1] + sorted[mid]) / 2;
};
const format = (ms) => (ms < 1000 ? `${ms.toFixed(0)} ms` : `${(ms / 1000).toFixed(2)} s`);

const only = process.argv.slice(2);
const unknown = only.filter((name) => !PROJECTS.some((p) => p.name === name));
if (unknown.length) throw new Error(`Unknown project: ${unknown.join(', ')}`);
const projects = PROJECTS.filter((p) => !only.length || only.includes(p.name));
const dirs = await Promise.all(projects.map(fetchProject));

console.log(`${cpus()[0].model}, Node ${process.version}, median wall time\n`);
console.log('| project | depcheck 1.4.7 | depclean | speedup |');
console.log('| --- | ---: | ---: | ---: |');
projects.forEach(({ name, runs }, i) => {
  const baseline = [];
  const subject = [];
  // Read every file once to warm the file cache, then interleave the runs so
  // drift affects both sides equally.
  spawnSync('git', ['-C', dirs[i], 'grep', '-q', '--all-match', '-e', 'depclean-warm-up']);
  for (let n = 0; n < runs; n += 1) {
    baseline.push(time([process.execPath, BASELINE], dirs[i]).elapsed);
    subject.push(time([SUBJECT], dirs[i]).elapsed);
  }
  const [before, after] = [median(baseline), median(subject)];
  console.log(`| ${name} | ${format(before)} | ${format(after)} | ${(before / after).toFixed(2)}x |`);
});
