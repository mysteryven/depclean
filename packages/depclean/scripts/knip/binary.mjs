import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const binary =
  process.env.DEPCLEAN_BINARY || fileURLToPath(new URL('../../../../target/release/depclean', import.meta.url));

export function run(args, options) {
  globalThis.depcleanRuns = (globalThis.depcleanRuns ?? 0) + 1;
  return spawnSync(binary, args, { encoding: 'utf8', maxBuffer: 1 << 28, ...options });
}
