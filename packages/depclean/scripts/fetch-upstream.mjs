// Puts the pinned depcheck sources next to the ported tests, so the suite can
// be validated against the original implementation.
import { execFileSync } from 'node:child_process';
import { cpSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';

const REPO = 'https://github.com/depcheck/depcheck.git';
const COMMIT = '9ff7081fe01fb2890c1ab73e79128e62b7cc7088';

const root = resolve(import.meta.dirname, '..');
const checkout = mkdtempSync(join(tmpdir(), 'depcheck-'));
const git = (...args) =>
  execFileSync('git', ['-C', checkout, ...args], { stdio: 'inherit' });

try {
  git('init', '-q');
  git('fetch', '-q', '--depth=1', REPO, COMMIT);
  git('checkout', '-q', 'FETCH_HEAD');
  for (const dir of ['src', 'bin', 'build']) {
    rmSync(join(root, dir), { recursive: true, force: true });
    cpSync(join(checkout, dir), join(root, dir), { recursive: true });
  }
} finally {
  rmSync(checkout, { recursive: true, force: true });
}
