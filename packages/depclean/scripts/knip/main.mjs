// Stands in for Knip's `main(options)`: asks the binary, and puts its report in
// the form of Knip's.
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { pathToFileURL } from 'node:url';
import { isDeepStrictEqual } from 'node:util';
import { run, withDefaults } from './binary.mjs';
import { checkFiles, checkOption } from './scope.mjs';

const KINDS = [
  'files',
  'subpaths',
  'exports',
  'types',
  'nsExports',
  'nsTypes',
  'enumMembers',
  'namespaceMembers',
  'duplicates',
  'unresolved',
  'catalog',
  'catalogReferences',
  'cycles',
  'dependencies',
  'devDependencies',
  'optionalPeerDependencies',
  'unlisted',
  'binaries',
];
// These make no difference without the feature they are about.
const HARMLESS = ['args', 'cwd', 'isShowProgress', 'noSuppressions'];

const toList = (value) => [value].flat().map(String);
const toInclude = (value) => ['--include', toList(value).join()];
const OPTIONS = {
  include: toInclude,
  includedIssueTypes: toInclude,
  config: (value) => ['--config', value],
  files: () => ['--files'],
  exports: () => ['--exports'],
  cycles: () => ['--cycles'],
  dependencies: () => ['--dependencies'],
  exclude: (value) => ['--exclude', toList(value).join()],
  excludedIssueTypes: (value) => ['--exclude', toList(value).join()],
  isProduction: () => ['--production'],
  isStrict: () => ['--strict'],
  tags: (value) => toList(value).map((tag) => `--tags=${tag}`),
  isIncludeEntryExports: () => ['--include-entry-exports'],
  'include-entry-exports': () => ['--include-entry-exports'],
  isIncludeSubpathExports: () => ['--include-subpath-exports'],
  'include-subpath-exports': () => ['--include-subpath-exports'],
};

// Ignoring an option could make a test pass that isn't about what it says.
function toArgs({ createdFrom: options }) {
  return Object.entries({ ...options, ...options.args }).flatMap(([name, value]) => {
    const isSet = value !== undefined && value !== false;
    if (name !== 'gitignore' ? !isSet : value !== false) return [];
    if (HARMLESS.includes(name)) return [];
    checkOption(name);
    if (!OPTIONS[name]) throw new Error(`depclean has no option like ${name}`);
    return OPTIONS[name](value);
  });
}

const { createOptions } = await import(`${pathToFileURL(process.env.KNIP_DIR)}/src/util/create-options.ts`);

/** Some tests change the configuration after Knip read it. */
async function withConfig({ createdFrom, parsedConfig }, run) {
  const { parsedConfig: original } = await createOptions(createdFrom);
  if (isDeepStrictEqual(parsedConfig, original)) return run([]);
  if (!isDeepStrictEqual(parsedConfig, JSON.parse(JSON.stringify(parsedConfig)))) {
    throw new Error("The changed configuration can't be written as JSON");
  }
  const dir = mkdtempSync(path.join(tmpdir(), 'depclean-config-'));
  try {
    const file = path.join(dir, 'knip.json');
    writeFileSync(file, JSON.stringify(parsedConfig));
    return run(['--config', file]);
  } finally {
    rmSync(dir, { recursive: true });
  }
}

// JSON has no patterns and no undefined, and the binary has no absolute paths.
function toHint(hint, cwd) {
  const { identifier, filePath } = hint;
  return {
    ...hint,
    ...(identifier.$regex !== undefined && { identifier: new RegExp(identifier.$regex) }),
    ...(filePath && { filePath: path.join(cwd, filePath) }),
    ...(hint.workspaceName === null && { workspaceName: undefined }),
  };
}

export async function main(options) {
  const { cwd, includedIssueTypes: included } = options;
  checkFiles(cwd);
  const read = (args) => {
    const { stdout, stderr } = run(args);
    if (!stdout) throw new Error(stderr);
    return JSON.parse(stdout);
  };
  const args = ['--directory', cwd, '--reporter', 'details', ...withDefaults(toArgs(options))];
  const report = await withConfig(options, (config) => read([...args, ...config]));
  const issues = Object.fromEntries(KINDS.map((type) => [type, {}]));
  const counters = { ...Object.fromEntries(KINDS.map((type) => [type, 0])), ...report.counters };
  for (const [type, files] of Object.entries(report.issues)) {
    if (!included[type]) {
      counters[type] = 0;
      continue;
    }
    for (const [file, found] of Object.entries(files)) {
      const entries = found.map((issue) => {
        const name = issue.parentSymbol ? `${issue.parentSymbol}.${issue.symbol}` : issue.symbol;
        return [name, { ...issue, type, filePath: path.join(cwd, file) }];
      });
      issues[type][file] = Object.fromEntries(entries);
    }
  }
  const includedWorkspaceDirs = report.workspaces.map((dir) => path.join(cwd, dir));
  const configurationHints = report.configurationHints.map((hint) => toHint(hint, cwd));
  const tagHints = new Set(report.tagHints.map((hint) => toHint(hint, cwd)));
  // It reads configuration without running it, so nothing can go wrong while loading.
  const hasConfigLoadErrors = false;
  return { issues, counters, configurationHints, tagHints, includedWorkspaceDirs, hasConfigLoadErrors };
}
