// Runs depcheck's own command line tests against the Rust binary. The specs
// stay unmodified: only the module they import the CLI from is replaced.
//
//   npm run test:rust
require('@babel/register');
const { spawn } = require('child_process');
const fs = require('fs');
const Module = require('module');
const path = require('path');
const Mocha = require('mocha');

const root = path.resolve(__dirname, '..');
const binary = process.env.DEPCLEAN_BINARY || path.join(root, '../../target/release/depclean');

// The suite runs with the detectors in src/component.json only, and expects
// others not to exist. A built depcheck has all of them, like the binary.
const { special: available } = require('../src/component.json');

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

const load = Module._load;
Module._load = function loadWithRust(request, parent, ...rest) {
  return request === '../src/cli' ? cli : load.call(this, request, parent, ...rest);
};

process.chdir(root);
const mocha = new Mocha({ timeout: 20000, reporter: process.env.MOCHA_REPORTER || 'dot' });
mocha.addFile(path.join(root, 'test/cli.js'));
mocha.run((failures) => {
  process.exitCode = failures ? 1 : 0;
});
