// Loaded into each process that runs Knip's tests. The tests stay unmodified:
// this only replaces what they start Knip with.
import { appendFileSync } from 'node:fs';
import { createRequire, registerHooks } from 'node:module';
import { afterEach, beforeEach } from 'node:test';
import { pathToFileURL } from 'node:url';

const knip = `${pathToFileURL(process.env.KNIP_DIR)}/`;
const installed = import.meta.resolve('knip');
const requireInstalled = createRequire(installed);
const replacements = {
  [`${knip}src/index.ts`]: new URL('main.mjs', import.meta.url).href,
  [`${knip}test/helpers/exec.ts`]: new URL('exec.mjs', import.meta.url).href,
};

registerHooks({
  resolve(specifier, context, next) {
    let result;
    try {
      result = next(specifier, context);
    } catch (error) {
      // Knip's sources come without `node_modules`. The knip on npm has the same ones.
      if (!context.parentURL?.startsWith(knip) || /^[./]/.test(specifier)) throw error;
      if (context.conditions.includes('require')) {
        // `require()` doesn't take another parent.
        result = { url: pathToFileURL(requireInstalled.resolve(specifier)).href, shortCircuit: true };
      } else {
        result = next(specifier, { ...context, parentURL: installed });
      }
    }
    return replacements[result.url] ? { ...result, url: replacements[result.url], shortCircuit: true } : result;
  },
});

// A test that passes without starting depclean only tests Knip's own code.
if (process.env.NODE_TEST_CONTEXT) {
  beforeEach(() => {
    globalThis.depcleanRuns = 0;
    globalThis.depcleanOutside = new Set();
  });
  afterEach((test) => {
    const run = {
      file: process.argv[1],
      name: test.name,
      runs: globalThis.depcleanRuns,
      outside: [...globalThis.depcleanOutside],
    };
    appendFileSync(process.env.DEPCLEAN_RUNS, `${JSON.stringify(run)}\n`);
  });
}
