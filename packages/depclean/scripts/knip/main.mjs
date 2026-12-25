// Stands in for Knip's `main(options)`: asks the binary, and puts its report in
// the form of Knip's. What depclean doesn't report must not look like "no
// issues", so reading it throws.
import path from 'node:path';
import { run } from './binary.mjs';

const DEPENDENCIES = ['dependencies', 'devDependencies', 'unlisted'];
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
  'optionalPeerDependencies',
  ...DEPENDENCIES,
];
const UNSUPPORTED = ['binaries'];

const withUnsupported = (object, included, none) => {
  for (const type of UNSUPPORTED) {
    // Knip doesn't look for these either.
    if (!included[type]) object[type] = none();
    else {
      Object.defineProperty(object, type, {
        get() {
          throw new Error(`depclean doesn't report ${type}`);
        },
      });
    }
  }
  return object;
};

// These make no difference without the feature they are about.
const HARMLESS = ['args', 'cwd', 'isShowProgress', 'noSuppressions'];

const toList = (value) => [value].flat().map(String);
// The dependencies come from another run. `files` keeps the list from being empty.
const toInclude = (value) => {
  const types = toList(value).flatMap((type) => type.split(','));
  const supported = types.filter((type) => !DEPENDENCIES.includes(type) && !UNSUPPORTED.includes(type));
  return ['--include', supported.join() || 'files'];
};
const OPTIONS = {
  include: toInclude,
  includedIssueTypes: toInclude,
  config: (value) => ['--config', value],
  files: () => ['--files'],
  exports: () => ['--exports'],
  cycles: () => ['--cycles'],
  dependencies: () => ['--include=files,unresolved'],
  exclude: (value) => ['--exclude', toList(value).join()],
  excludedIssueTypes: (value) => ['--exclude', toList(value).join()],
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
    if (!isSet || HARMLESS.includes(name)) return [];
    if (!OPTIONS[name]) throw new Error(`depclean has no option like ${name}`);
    return OPTIONS[name](value);
  });
}

export async function main(options) {
  const { cwd, includedIssueTypes: included } = options;
  const read = (args) => {
    const { stdout, stderr } = run(args);
    if (!stdout) throw new Error(stderr);
    return JSON.parse(stdout);
  };
  const report = read(['--knip', '--directory', cwd, '--reporter', 'json', ...toArgs(options)]);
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

  // Dependencies come from the default command.
  if (DEPENDENCIES.some((type) => included[type])) {
    const add = (type, filePath, symbol) => {
      if (!included[type]) return;
      issues[type][filePath] ??= {};
      issues[type][filePath][symbol] = { type, filePath, symbol };
      counters[type] += 1;
    };
    const { missing, ...unused } = read([cwd, '--json']);
    for (const type of ['dependencies', 'devDependencies']) {
      for (const name of unused[type]) add(type, 'package.json', name);
    }
    for (const [name, files] of Object.entries(missing)) {
      for (const file of files) add('unlisted', path.relative(cwd, file).replaceAll(path.sep, '/'), name);
    }
  }
  return {
    issues: withUnsupported(issues, included, () => ({})),
    counters: withUnsupported(counters, included, () => 0),
  };
}
