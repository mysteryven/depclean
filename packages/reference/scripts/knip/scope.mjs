import { readdirSync } from 'node:fs';
import path from 'node:path';

// depclean does what Knip does with its default configuration, or with
// `--production`. Test cases that need one of these other options are out of
// scope, unless they pass anyway. Any other missing option makes a case fail.
const COMMAND_LINE = [
  // Fixing
  ...['--fix', '-f', '--fix-type', '--allow-remove-files', '--format', '-F'],
  // Suppressions
  ...['--suppress-all', '--prune-suppressions', '--check-suppressions', '--suppressions-location'],
  // Tracing and debugging
  ...[
    '--trace',
    '--trace-dependency',
    '--trace-export',
    '--trace-file',
    '--debug',
    '-d',
    '--memory',
    '--memory-realtime',
  ],
  ...['--performance', '--performance-fn', '--duration', '-u'],
  // Other files than the default ones
  ...['--workspace', '-W', '--use-tsconfig-files', '--tsConfig', '-t', '--no-gitignore'],
  // Running again
  ...['--cache', '--cache-location', '--watch', '-w'],
  // Output
  ...['--reporter-options', '--preprocessor', '--preprocessor-options', '--output-file', '--max-issues'],
  ...['--max-show-issues', '--treat-config-hints-as-errors', '--treat-tag-hints-as-errors'],
];

/** The same ones, as Knip's `createOptions` calls them. */
const OPTIONS = [
  ...['isFix', 'fixTypes', 'fix-type', 'isRemoveFiles', 'allow-remove-files', 'isFormat', 'fix', 'format'],
  ...['workspace', 'isUseTscFiles', 'use-tsconfig-files', 'tsConfig', 'gitignore', 'no-gitignore'],
  ...['cache', 'isCache', 'isWatch', 'watch', 'isSession', 'isTrace', 'trace'],
];

const REPORTERS = ['symbols', 'json'];

// Languages for components, which depclean doesn't follow imports in. Test cases
// that fail and have such a file in their fixture are out of scope too.
const LANGUAGES = ['.astro', '.gjs', '.gts', '.marko', '.mdx', '.svelte', '.tsrx', '.vue'];

const outside = (name) => {
  (globalThis.depcleanOutside ??= new Set()).add(name);
};

export function checkArgs(args) {
  args.forEach((arg, index) => {
    const [name, value = args[index + 1]] = arg.split('=');
    if (COMMAND_LINE.includes(name)) outside(name);
    if (name === '--reporter' && !REPORTERS.includes(value)) outside(`--reporter ${value}`);
  });
}

export function checkOption(name) {
  if (OPTIONS.includes(name)) outside(name);
}

export function checkFiles(dir) {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (entry.name === 'node_modules') continue;
    if (entry.isDirectory()) checkFiles(path.join(dir, entry.name));
    else if (LANGUAGES.includes(path.extname(entry.name))) outside(path.extname(entry.name));
  }
}
