// Records what Knip finds in the scripts of its own tests, for the Rust tests:
//   node scripts/knip/record-scripts.mjs
import { spawnSync } from 'node:child_process';
import { appendFileSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { registerHooks } from 'node:module';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const repository = path.resolve(import.meta.dirname, '../../../..');
const knip = path.join(repository, 'third_party/knip/packages/knip');
const root = path.join(knip, 'fixtures/binaries');
const TESTS = ['get-inputs-from-scripts', 'npm-exec', 'npx'];

// `binary:tsc ? ! @dir`: the type, the name, optional, production, and where.
const show = ({ type, specifier, optional, production, dir, pluginName, catalogName }) => {
  const kind = pluginName ? `${type}(${pluginName})` : catalogName ? `${type}(${catalogName})` : type;
  return `${kind}:${specifier}${optional ? ' ?' : ''}${production ? ' !' : ''}${dir ? ` @${dir}` : ''}`;
};

const record = (find) => (scripts, options) => {
  const inputs = find(scripts, options);
  const { cwd, rootCwd, manifest, manifestDir, isForwardedArgs, optionalBinaries, containingFilePath } = options;
  const names = ['.', 'dir', 'scripts', 'packages/app', 'packages/lib', 'packages/other'];
  const dirs = names.map((name) => path.join(rootCwd, name));
  const manifests = dirs.flatMap((dir) => {
    const found = options.getManifest(dir);
    return found ? [[dir, found.scripts]] : [];
  });
  const given = {
    scripts: manifest.scripts && Object.keys(manifest.scripts).length ? manifest.scripts : undefined,
    dependencies: manifest.devDependencies,
    dir: cwd === rootCwd ? undefined : cwd,
    file: containingFilePath === path.join(rootCwd, 'package.json') ? undefined : containingFilePath,
    manifestDir,
    manifests: manifests.length ? Object.fromEntries(manifests) : undefined,
    isForwarded: isForwardedArgs || undefined,
    isOptional: optionalBinaries || undefined,
  };
  const line = JSON.stringify([[scripts].flat(), inputs.map(show), given]);
  appendFileSync(process.env.RECORD, `${line.replaceAll(root, '$ROOT')}\n`);
  return inputs;
};

if (process.env.RECORD) {
  const installed = import.meta.resolve('knip');
  const source = pathToFileURL(path.join(knip, 'src/binaries/index.ts')).href;
  registerHooks({
    resolve(specifier, context, next) {
      let result;
      try {
        result = next(specifier, context);
      } catch (error) {
        if (/^[./]/.test(specifier)) throw error;
        result = next(specifier, { ...context, parentURL: installed });
      }
      const isTest = context.parentURL?.includes('/test/');
      return result.url === source && isTest ? { ...result, url: `${source}?record`, shortCircuit: true } : result;
    },
    load(url, context, next) {
      if (url !== `${source}?record`) return next(url, context);
      const code = `import { _getInputsFromScripts as find } from ${JSON.stringify(source)};
        export const _getInputsFromScripts = globalThis.recordScripts(find);`;
      return { format: 'module', source: code, shortCircuit: true };
    },
  });
  globalThis.recordScripts = record;
} else {
  const dir = mkdtempSync(path.join(tmpdir(), 'depclean-'));
  const output = path.join(dir, 'cases');
  for (const name of TESTS) {
    const args = ['--import', fileURLToPath(import.meta.url), path.join(knip, `test/util/${name}.test.ts`)];
    const { status, stdout } = spawnSync('node', args, { env: { ...process.env, RECORD: output }, encoding: 'utf8' });
    if (status) throw new Error(stdout);
  }
  const lines = [...new Set(readFileSync(output, 'utf8').trim().split('\n'))];
  writeFileSync(path.join(repository, 'src/project/commands/cases.json'), `[\n${lines.join(',\n')}\n]\n`);
  rmSync(dir, { recursive: true });
  console.log(`${lines.length} cases`);
}
