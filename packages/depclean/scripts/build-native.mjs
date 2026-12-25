// Builds the Rust scanner and puts it where src and dist load it from.
import { execFileSync } from 'node:child_process';
import { copyFileSync, renameSync } from 'node:fs';
import { join, resolve } from 'node:path';

const root = resolve(import.meta.dirname, '..');
const output = execFileSync(
  'cargo',
  ['build', '--release', '-p', 'depclean_napi', '--message-format=json-render-diagnostics'],
  { cwd: root, encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'], maxBuffer: 1 << 28 },
);
const library = output
  .split('\n')
  .filter(Boolean)
  .map((line) => JSON.parse(line))
  .find((message) => message.reason === 'compiler-artifact' && message.target.name === 'depclean_napi')
  .filenames.find((file) => /\.(dylib|so|dll)$/.test(file));

// Replace the file instead of writing into it: macOS kills processes that load
// a signed library modified in place.
const target = join(root, 'depclean.node');
copyFileSync(library, `${target}.tmp`);
renameSync(`${target}.tmp`, target);
