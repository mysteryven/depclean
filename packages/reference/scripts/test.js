// The mocha CLI loads specs with import(), which leaves `module.parent` unset
// and breaks proxyquire. Loading them with require() keeps the specs unmodified.
require('@babel/register');
const fs = require('fs');
const path = require('path');
const Mocha = require('mocha');

process.chdir(path.resolve(__dirname, '..'));

const mocha = new Mocha({
  timeout: 20000,
  reporter: process.env.MOCHA_REPORTER || 'dot',
  forbidOnly: Boolean(process.env.CI),
});
for (const dir of ['test', 'test/special']) {
  for (const file of fs.readdirSync(dir).sort()) {
    if (file.endsWith('.js')) mocha.addFile(path.resolve(dir, file));
  }
}
mocha.run((failures) => {
  process.exitCode = failures ? 1 : 0;
});
