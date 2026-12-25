// Stands in for Knip's `main(options)`: asks the binary, and puts its report in
// the form of Knip's.
import path from 'node:path';
import { run } from './binary.mjs';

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
const EXPORTS = ['exports', 'types', 'nsExports', 'nsTypes'];
// These make no difference without the feature they are about.
const HARMLESS = ['args', 'cwd', 'isShowProgress'];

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
  noSuppressions: () => ['--no-suppressions'],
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
  const isIncluded = ([type]) => included[type];
  const fullName = ({ parentSymbol, symbol }) => (parentSymbol ? `${parentSymbol}.${symbol}` : symbol);
  // Knip lists a suppressed export without the namespace that has it.
  const suppressedName = (issue, type) => (EXPORTS.includes(type) ? issue.symbol : fullName(issue));
  const toRecords = (found, toName) => {
    const records = Object.fromEntries(KINDS.map((type) => [type, {}]));
    for (const [type, files] of Object.entries(found).filter(isIncluded)) {
      for (const [file, issues] of Object.entries(files)) {
        const entries = issues.map((issue) => [
          toName(issue, type),
          { ...issue, type, filePath: path.join(cwd, file) },
        ]);
        records[type][file] = Object.fromEntries(entries);
      }
    }
    return records;
  };
  const counters = { ...Object.fromEntries(KINDS.map((type) => [type, 0])), ...report.counters };
  for (const type of KINDS) if (!included[type]) counters[type] = 0;
  const suppressedIssues = toRecords(report.suppressed, suppressedName);
  return { issues: toRecords(report.issues, fullName), suppressedIssues, counters };
}
