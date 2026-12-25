// Stands in for the helper that starts Knip's CLI.
import { run } from './binary.mjs';
import { checkArgs } from './scope.mjs';

const { stdout: help } = run(['--knip', '--help']);
const supported = help.match(/--?[a-z][a-z-]*/g);

export const runtime = process.argv[0];
export const cliPath = 'depclean';

export function exec(command, { cwd, env }) {
  const all = Array.isArray(command) ? command : command.replace(/^knip/, '').trim().split(' ').filter(Boolean);
  checkArgs(all);
  // depclean never shows progress.
  const args = all.filter((arg) => !['--no-progress', '-n'].includes(arg));
  // The binary fails for these too, but this says more.
  const unknown = args.find((arg) => arg.startsWith('-') && !supported.includes(arg.split('=')[0]));
  if (unknown) throw new Error(`depclean has no option ${unknown}`);
  const { stdout, stderr, status } = run(['--knip', ...args], { cwd, env: { ...process.env, ...env, NO_COLOR: '1' } });
  return { stdout: stdout.trim(), stderr: stderr.trim(), status };
}
