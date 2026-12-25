// Stands in for Knip's `main(options)`: asks the binary, and puts its report in
// the form of Knip's. What depclean doesn't report must not look like "no
// issues", so reading it throws.
import path from 'node:path';
import { run } from './binary.mjs';

const UNSUPPORTED = [
  'subpaths',
  'optionalPeerDependencies',
  'binaries',
  'catalog',
  'unresolved',
  'exports',
  'types',
  'nsExports',
  'nsTypes',
  'enumMembers',
  'namespaceMembers',
  'duplicates',
  'cycles',
];

const withUnsupported = (object) => {
  for (const type of UNSUPPORTED) {
    Object.defineProperty(object, type, {
      get() {
        throw new Error(`depclean doesn't report ${type}`);
      },
    });
  }
  return object;
};

// These make no difference without the feature they are about.
const HARMLESS = ['args', 'cwd', 'isShowProgress', 'noSuppressions'];

// Ignoring an option could make a test pass that isn't about what it says.
function checkOptions({ createdFrom: options }) {
  for (const [name, value] of Object.entries({ ...options, ...options.args })) {
    const isSet = value !== undefined && value !== false;
    if (isSet && !HARMLESS.includes(name)) throw new Error(`depclean has no option like ${name}`);
  }
}

export async function main(options) {
  checkOptions(options);
  const { cwd } = options;
  const read = (args) => {
    const { stdout, stderr } = run(args);
    if (!stdout) throw new Error(stderr);
    return JSON.parse(stdout);
  };
  const report = read([cwd, '--json']);
  const { files, counters: fileCounters } = read(['--knip', '--directory', cwd, '--reporter', 'json']);
  const issues = { files: {}, dependencies: {}, devDependencies: {}, unlisted: {} };
  const counters = { ...fileCounters, dependencies: 0, devDependencies: 0, unlisted: 0 };
  const add = (type, filePath, symbol) => {
    issues[type][filePath] ??= {};
    issues[type][filePath][symbol] = { type, filePath, symbol };
    counters[type] += 1;
  };
  for (const file of files) {
    issues.files[file] = { [file]: { type: 'files', filePath: path.join(cwd, file), symbol: file } };
  }
  for (const type of ['dependencies', 'devDependencies']) {
    for (const name of report[type]) add(type, 'package.json', name);
  }
  for (const [name, files] of Object.entries(report.missing)) {
    for (const file of files) add('unlisted', path.relative(cwd, file).replaceAll(path.sep, '/'), name);
  }
  return { issues: withUnsupported(issues), counters: withUnsupported(counters) };
}
