// Stands in for the helper that starts Knip's CLI.
import { run, withDefaults } from './binary.mjs';
import { checkArgs, checkFiles } from './scope.mjs';

export const runtime = process.argv[0];
export const cliPath = 'depclean';

export function exec(command, { cwd, env }) {
  const all = Array.isArray(command) ? command : command.replace(/^knip/, '').trim().split(' ').filter(Boolean);
  checkArgs(all);
  checkFiles(cwd);
  // depclean never shows progress.
  const args = all.filter((arg) => !['--no-progress', '-n'].includes(arg));
  const { stdout, stderr, status } = run(withDefaults(args), { cwd, env: { ...process.env, ...env, NO_COLOR: '1', CI: '', GITHUB_ACTIONS: '' } });
  // A test that expects a failure must not pass because of this.
  if (stderr.startsWith('Unknown option')) throw new Error(stderr);
  return { stdout: stdout.trim(), stderr: stderr.trim(), status };
}
