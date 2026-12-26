// Runs depcheck's own tests against the Rust binary. The specs stay unmodified:
// only the modules they import depcheck from are replaced.
//
//   cargo build --release
//   npm run test:rust                all specs
//   npm run test:rust -- cli jest    only the named ones
require('@babel/register');
const { execFile, spawn } = require('child_process');
const fs = require('fs');
const Module = require('module');
const os = require('os');
const path = require('path');
const Mocha = require('mocha');
const { special: available } = require('../src/component.json');
const { getContent } = require('../src/utils/file');

const root = path.resolve(__dirname, '..');
const binary = process.env.DEPCLEAN_BINARY || path.join(root, '../../target/release/depclean');

// The suite runs with the detectors in src/component.json only, and expects
// others not to exist. A built depcheck has all of them, like the binary.
function limitSpecials(args) {
  const isSpecials = (arg) => arg.startsWith('--specials=');
  const given = args.find(isSpecials);
  const names = given ? given.slice('--specials='.length).split(',') : available;
  const specials = names.filter((name) => available.includes(name));
  return [...args.filter((arg) => !isSpecials(arg)), `--specials=${specials}`];
}

function cli(givenArgs, log, error, exit) {
  const args = limitSpecials(givenArgs);
  // One spec fakes a working directory that doesn't exist, which no process can
  // start in. Pass it as the argument instead.
  const cwd = process.cwd();
  const child = fs.existsSync(cwd) ? spawn(binary, args, { cwd }) : spawn(binary, [cwd, ...args], { cwd: root });
  let stdout = '';
  let stderr = '';
  child.stdout.setEncoding('utf8').on('data', (data) => (stdout += data));
  child.stderr.setEncoding('utf8').on('data', (data) => (stderr += data));
  child.on('error', (err) => {
    error(String(err));
    exit(-1);
  });
  child.on('close', (code) => {
    if (stdout) log(stdout.replace(/\n$/, ''));
    if (stderr) error(stderr.replace(/\n$/, ''));
    exit(code === 255 ? -1 : code);
  });
}

function parseManifest(content) {
  try {
    return JSON.parse(content);
  } catch {
    return null;
  }
}

// Stands in for `src/special/<name>.js`, which maps a file to the packages it
// uses. Sets up a project with that file and asks the binary what it uses.
// `installed` has the source of packages that only exist in the spec.
function special(name, installed = () => ({})) {
  return async (filename, deps = [], rootDir = path.dirname(filename)) => {
    const inRoot = path.relative(rootDir, path.resolve(rootDir, filename));
    let file = inRoot.startsWith('..') ? path.basename(filename) : inRoot;
    // A file the spec only names has no content.
    let content = await getContent(filename).catch(() => '');

    // Specs with a real directory rely on the packages installed in it or above.
    const specials = path.join(root, 'test/special');
    const isReal = path.resolve(rootDir).startsWith(path.join(root, 'test'));
    const siblings = rootDir === specials ? specials : path.dirname(rootDir);
    const parent = isReal ? siblings : os.tmpdir();
    const project = fs.mkdtempSync(path.join(parent, 'temp-rust-'));
    try {
      // Configuration can refer to files next to it.
      if (rootDir.startsWith(path.join(root, 'test/fake_modules'))) {
        fs.cpSync(rootDir, project, { recursive: true });
      }
      for (const [dep, source] of Object.entries(installed(deps))) {
        const dir = path.join(project, 'node_modules', dep);
        fs.mkdirSync(dir, { recursive: true });
        fs.writeFileSync(path.join(dir, 'package.json'), '{}');
        fs.writeFileSync(path.join(dir, 'index.js'), source);
      }

      let manifest = {};
      if (file === 'package.json') {
        manifest = parseManifest(content);
        // The binary can't check a project whose own manifest is invalid.
        if (!manifest) {
          manifest = {};
          file = 'nested/package.json';
        }
      }
      const known = { ...manifest.dependencies, ...manifest.devDependencies };
      const added = deps.filter((dep) => !(dep in known)).map((dep) => [dep, '*']);
      manifest.devDependencies = { ...manifest.devDependencies, ...Object.fromEntries(added) };
      content = file === 'package.json' ? JSON.stringify(manifest) : content;
      fs.writeFileSync(path.join(project, 'package.json'), JSON.stringify(manifest));
      fs.mkdirSync(path.dirname(path.join(project, file)), { recursive: true });
      fs.writeFileSync(path.join(project, file), content);

      // Run only this detector, and only on this file.
      const args = [
        project,
        '--json',
        '--parsers=none:none',
        `--specials=${name}`,
        `--ignore-patterns=/*,!/${file.split(path.sep)[0]}`,
      ];
      const report = await new Promise((resolve, reject) => {
        execFile(binary, args, (error, stdout, stderr) => {
          if (stdout) resolve(JSON.parse(stdout));
          else reject(new Error(stderr || error));
        });
      });
      const target = path.join(project, file);
      return Object.keys(report.using).filter((dep) => report.using[dep].includes(target));
    } finally {
      fs.rmSync(project, { recursive: true });
    }
  };
}

// The karma spec replaces the modules that find and read the plugins.
function proxyquire(request, stubs) {
  const name = path.basename(request);
  return special(name, (deps) => {
    const sources = deps.map((dep) => {
      const main = stubs.resolve.sync(dep);
      return [dep, main && stubs.fs.readFileSync(main)];
    });
    return Object.fromEntries(sources.filter(([, source]) => source));
  });
}
proxyquire.noCallThru = () => proxyquire;

const replacements = {
  '../src/cli': cli,
  proxyquire,
};
const load = Module._load;
Module._load = function loadWithRust(request, parent, ...rest) {
  if (Object.hasOwn(replacements, request)) return replacements[request];
  const name = /^\.\.\/\.\.\/src\/special\/([\w-]+)$/.exec(request)?.[1];
  return name ? special(name) : load.call(this, request, parent, ...rest);
};

process.chdir(root);
const specs = {
  cli: 'test/cli.js',
  ...Object.fromEntries(fs.readdirSync('test/special').filter((file) => file.endsWith('.js')).map((file) => [file.slice(0, -3), `test/special/${file}`])),
};
const names = process.argv.slice(2);
const unknown = names.filter((name) => !specs[name]);
if (unknown.length) throw new Error(`Unknown specs: ${unknown.join(', ')}`);
const mocha = new Mocha({ timeout: 20000, reporter: process.env.MOCHA_REPORTER || 'dot' });
for (const name of names.length ? names : Object.keys(specs)) mocha.addFile(path.join(root, specs[name]));
mocha.run((failures) => {
  process.exitCode = failures ? 1 : 0;
});
