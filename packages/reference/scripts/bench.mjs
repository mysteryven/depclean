// Times depclean, Knip and depcheck on pinned real-world projects, and prints the
// table of the README. The packages of the projects aren't installed, so these are
// projects that Knip can read without them.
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
  { name: 'three.js', repo: 'mrdoob/three.js', commit: '0af9729d0c143a86a1d725d6e2c3ad83301f3f34', runs: 5 },
  { name: 'vscode', repo: 'microsoft/vscode', commit: 'f220831ea2d946c0dcb0f3eaa480eb435a2c1260', runs: 3 },
];

const modules = join(root, 'node_modules');
const depclean = process.env.DEPCLEAN_BINARY ?? join(root, '../../target/release/depclean');
// How each one looks for unused dependencies, and what it exits with if that worked.
const TOOLS = [
  { name: 'depclean', command: (dir) => [depclean, dir], codes: [0, 1] },
  {
    name: 'Knip',
    command: (dir) => [process.execPath, join(modules, 'knip/bin/knip.js'), '--dependencies', '--directory', dir],
    codes: [0, 1],
  },
  {
    name: 'depcheck',
    command: (dir) => [process.execPath, join(modules, 'depcheck/bin/depcheck.js'), dir],
    codes: [0, 255],
  },
];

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

function time({ name, command, codes }, dir) {
  const [program, ...args] = command(dir);
  const start = performance.now();
  const { status, stderr } = spawnSync(program, args, { encoding: 'utf8', maxBuffer: 1 << 30 });
  const elapsed = performance.now() - start;
  if (!codes.includes(status)) throw new Error(`${name} failed on ${dir}\n${stderr}`);
  return elapsed;
}

const median = (values) => {
  const sorted = values.toSorted((a, b) => a - b);
  const mid = sorted.length >> 1;
  return sorted.length % 2 ? sorted[mid] : (sorted[mid - 1] + sorted[mid]) / 2;
};
const format = (ms) => `${(ms / 1000).toFixed(2)} s`;

const only = process.argv.slice(2);
const unknown = only.filter((name) => !PROJECTS.some((p) => p.name === name));
if (unknown.length) throw new Error(`Unknown project: ${unknown.join(', ')}`);
const projects = PROJECTS.filter((p) => !only.length || only.includes(p.name));
const dirs = await Promise.all(projects.map(fetchProject));

console.log(`${cpus()[0].model}, Node ${process.version}, median wall time\n`);
console.log(`| Project | ${TOOLS.map(({ name }) => name).join(' | ')} |`);
console.log(`| --- |${' ---: |'.repeat(TOOLS.length)}`);
projects.forEach(({ name, repo, runs }, i) => {
  // Read every file once to warm the file cache, then take turns so that drift
  // affects all of them.
  spawnSync('git', ['-C', dirs[i], 'grep', '-q', '--all-match', '-e', 'depclean-warm-up']);
  const times = TOOLS.map(() => []);
  for (let n = 0; n < runs; n += 1) TOOLS.forEach((tool, index) => times[index].push(time(tool, dirs[i])));
  const cells = times.map((values) => format(median(values)));
  console.log(`| [${name}](https://github.com/${repo}) | ${cells.join(' | ')} |`);
});
