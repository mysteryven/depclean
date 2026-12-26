import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const binary =
  process.env.DEPCLEAN_BINARY || fileURLToPath(new URL('../../../../target/release/depclean', import.meta.url));

// Knip reports everything unless told otherwise, and depclean only dependencies.
const CHOICES = ['--files', '--exports', '--dependencies', '--cycles'];
const ADD_ONS = ['nsExports', 'nsTypes'];
export function withDefaults(args) {
  const isChoice = (arg, index) => {
    const [name, value = args[index + 1]] = arg.split('=');
    return CHOICES.includes(name) || (name === '--include' && !value?.split(',').every((kind) => ADD_ONS.includes(kind)));
  };
  return args.some(isChoice) ? args : ['--include', 'all', ...args];
}

export function run(args, options) {
  globalThis.depcleanRuns = (globalThis.depcleanRuns ?? 0) + 1;
  return spawnSync(binary, args, { encoding: 'utf8', maxBuffer: 1 << 28, ...options });
}
