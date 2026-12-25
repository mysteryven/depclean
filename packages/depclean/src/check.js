import path from 'path';
import debug from 'debug';
import isCore from 'is-core-module';
import lodash from 'lodash';
import readdirp from 'readdirp';
import { Minimatch } from 'minimatch';
import requirePackageName from 'require-package-name';
import { loadModuleData, readJSON } from './utils';
import getNodes from './utils/parser';
import createScanner from './utils/scanner';
import { getAtTypesName } from './utils/typescript';
import { availableParsers } from './constants';

const debugFile = debug('depcheck:checkFile');
const debugUsing = debug('depcheck:checkFile:using');
const debugFileError = debug('depcheck:checkFile:error');

function isModule(dir) {
  try {
    readJSON(path.resolve(dir, 'package.json'));
    return true;
  } catch (error) {
    return false;
  }
}

function mergeUsing(target, source) {
  Object.keys(source).forEach((filename) => {
    target[filename] = (target[filename] || []).concat(source[filename]);
  });
}

// Runs every detector on every node, in order. This is the hot loop: it sees
// each AST node of the project, so it avoids allocating per node.
function detect(detectors, nodes, deps) {
  const found = [];
  for (let i = 0; i < nodes.length; i += 1) {
    for (let j = 0; j < detectors.length; j += 1) {
      let result;
      try {
        result = detectors[j](nodes[i], deps);
      } catch (error) {
        result = [];
      }
      if (!Array.isArray(result)) {
        found.push(result);
      } else if (result.length) {
        found.push(...result);
      }
    }
  }
  return found;
}

// Apply imports map from package.json to a discovered dependency.  If the
// dependency starts with '#' and we have a matching entry in "imports" in
// the package.json we'll substitute the possible mapped imports in place of
// that dependency.
//
// Conditions can be well-known ones implemented by node, TypeScript, or webpack like
// "import", "browser", "types", or "require".  They can also be custom ones as configurable
// in webpack configuration or using the enhanced-resolve package.
//
// See also:
//   - https://nodejs.org/api/packages.html#subpath-imports
//   - https://www.typescriptlang.org/docs/handbook/esm-node.html
//   - https://webpack.js.org/configuration/resolve/#resolveconditionnames
function applyImportsMap(importsMap, dep) {
  const resolvedDeps = [];

  function accumulateDeps(v, wildcardMatch) {
    if (v) {
      if (typeof v === 'string') {
        resolvedDeps.push(
          wildcardMatch && v.includes('*')
            ? v.replaceAll('*', wildcardMatch)
            : v,
        );
      } else if (typeof v === 'object') {
        Object.values(v).forEach((vv) => accumulateDeps(vv, wildcardMatch));
      }
    }
  }

  // Match input against the path pattern; if it matches, and there was a wildcard in the pattern,
  // return the part of the input that matched the wildcard.  If there was no wildcard, return
  // an empty string.
  function matchPathPattern(pattern, input) {
    if (pattern.includes('*')) {
      const escapedPattern = pattern.replace(/[-/\\^$*+?.()|[\]{}]/g, '\\$&');
      const regexPattern = escapedPattern.replace(/\\\*/g, '.*');
      debug('depcheck:applyImportsMap:matchPathPattern:regexPattern')(
        pattern,
        input,
        regexPattern,
      );
      const regex = new RegExp(`^${regexPattern}$`);
      const match = input.match(regex);
      if (match) {
        return match[0];
      }
    } else if (pattern === input) {
      return '';
    }
    return null;
  }

  if (dep.startsWith('#')) {
    Object.entries(importsMap).forEach((m) => {
      const match = matchPathPattern(m[0], dep);
      if (match !== null) {
        accumulateDeps(m[1], match);
      }
    });
    if (resolvedDeps.length) {
      debug('depcheck:applyImportsMap:resolved')(dep, resolvedDeps);
      return resolvedDeps;
    }
    debug('depcheck:applyImportsMap:unresolved')(dep);
  }
  return [dep];
}

function discoverPropertyDep(rootDir, deps, property, depName) {
  const { metadata } = loadModuleData(depName, rootDir);
  if (!metadata) return [];
  const propertyDeps = Object.keys(metadata[property] || {});
  return lodash.intersection(deps, propertyDeps);
}

async function getDependencies({
  deps,
  dir,
  filename,
  detectors,
  importsMap,
  parser,
  scan,
}) {
  const scanned = await scan(filename, parser);
  const result = scanned ? null : await parser(filename, deps, dir);

  // when parser returns string array, skip detector step and treat them as dependencies.
  const dependencies =
    !scanned && lodash.isArray(result) && result.every(lodash.isString)
      ? result
      : lodash(scanned || detect(detectors, getNodes(result), deps))
          .uniq()
          .flatMap(lodash.partial(applyImportsMap, importsMap))
          .map(requirePackageName)
          .thru((_dependencies) =>
            parser === availableParsers.typescript
              ? // If this is a typescript file, importing foo would also use @types/foo, but
                // only if @types/foo is already a specified dependency.
                lodash(_dependencies)
                  .map((dependency) => {
                    const atTypesName = getAtTypesName(dependency);
                    return deps.includes(atTypesName)
                      ? [dependency, atTypesName]
                      : [dependency];
                  })
                  .flatten()
                  .value()
              : _dependencies,
          )
          .value();

  if (!dependencies.length) return [];

  const discover = lodash.partial(discoverPropertyDep, dir, deps);
  const discoverPeerDeps = lodash.partial(discover, 'peerDependencies');
  const discoverOptionalDeps = lodash.partial(discover, 'optionalDependencies');
  const peerDeps = lodash(dependencies).map(discoverPeerDeps).flatten().value();
  const optionalDeps = lodash(dependencies)
    .map(discoverOptionalDeps)
    .flatten()
    .value();

  return lodash(dependencies)
    .concat(peerDeps)
    .concat(optionalDeps)
    .filter((dep) => dep && dep !== '.' && dep !== '..') // TODO why need check?
    .filter((dep) => !isCore(dep))
    .uniq()
    .value();
}

function checkFile({
  deps,
  detectors,
  dir,
  filename,
  importsMap,
  parsers,
  scan,
}) {
  debugFile(filename);

  const targets = parsers
    .filter(({ matcher }) => matcher.match(filename))
    .flatMap(({ parser }) => parser);

  return targets.map((parser) =>
    getDependencies({
      deps,
      detectors,
      dir,
      filename,
      importsMap,
      parser,
      scan,
    }).then(
      (using) => {
        if (using.length) {
          debugUsing(filename, parser, using);
        }
        return {
          using: {
            [filename]: using,
          },
        };
      },
      (error) => {
        debugFileError(filename, parser, error);
        return {
          invalidFiles: {
            [filename]: error,
          },
        };
      },
    ),
  );
}

function checkDirectory({
  dir,
  rootDir,
  ignorer,
  importsMap,
  deps,
  parsers,
  detectors,
}) {
  debug('depcheck:checkDirectory')(dir);

  // Compile each glob once rather than once per file.
  const matchers = Object.keys(parsers).map((glob) => ({
    matcher: new Minimatch(glob, { dot: true }),
    parser: parsers[glob],
  }));

  const scan = createScanner(deps, detectors);

  return new Promise((resolve) => {
    const promises = [];

    const finder = readdirp(dir, {
      fileFilter: (entry) => !ignorer.ignores(entry.path),
      directoryFilter: (entry) =>
        !ignorer.ignores(entry.path) && !isModule(entry.fullPath),
    });

    finder.on('data', (entry) => {
      promises.push(
        ...checkFile({
          deps,
          detectors,
          dir: rootDir,
          filename: entry.fullPath,
          importsMap,
          parsers: matchers,
          scan,
        }),
      );
    });

    finder.on('warn', (error) => {
      debug('depcheck:checkDirectory:error')(dir, error);

      promises.push(
        Promise.resolve({
          invalidDirs: {
            [error.path]: error,
          },
        }),
      );
    });

    finder.on('end', () => {
      resolve(
        Promise.all(promises).then((results) => {
          const merged = { using: {}, invalidFiles: {}, invalidDirs: {} };
          results.forEach((current) => {
            mergeUsing(merged.using, current.using || {});
            Object.assign(merged.invalidFiles, current.invalidFiles);
            Object.assign(merged.invalidDirs, current.invalidDirs);
          });
          return merged;
        }),
      );
    });
  });
}

function buildResult({
  result,
  deps,
  devDeps,
  peerDeps,
  optionalDeps,
  skipMissing,
}) {
  const usingDepsLookup = lodash(result.using)
    // { f1:[d1,d2,d3], f2:[d2,d3,d4] }
    .toPairs()
    // [ [f1,[d1,d2,d3]], [f2,[d2,d3,d4]] ]
    .map(([file, dep]) => [dep, lodash.times(dep.length, () => file)])
    // [ [ [d1,d2,d3],[f1,f1,f1] ], [ [d2,d3,d4],[f2,f2,f2] ] ]
    .map((pairs) => lodash.zip(...pairs))
    // [ [ [d1,f1],[d2,f1],[d3,f1] ], [ [d2,f2],[d3,f2],[d4,f2]] ]
    .flatten()
    // [ [d1,f1], [d2,f1], [d3,f1], [d2,f2], [d3,f2], [d4,f2] ]
    .groupBy(([dep]) => dep)
    // { d1:[ [d1,f1] ], d2:[ [d2,f1],[d2,f2] ], d3:[ [d3,f1],[d3,f2] ], d4:[ [d4,f2] ] }
    .mapValues((pairs) => pairs.map(lodash.last))
    // { d1:[ f1 ], d2:[ f1,f2 ], d3:[ f1,f2 ], d4:[ f2 ] }
    .value();

  const usingDeps = Object.keys(usingDepsLookup);

  const missingDepsLookup = skipMissing
    ? []
    : (() => {
        const allDeps = deps
          .concat(devDeps)
          .concat(peerDeps)
          .concat(optionalDeps);

        const missingDeps = lodash.difference(usingDeps, allDeps);
        return lodash(missingDeps)
          .map((missingDep) => [missingDep, usingDepsLookup[missingDep]])
          .fromPairs()
          .value();
      })();

  return {
    dependencies: lodash.difference(deps, usingDeps),
    devDependencies: lodash.difference(devDeps, usingDeps),
    missing: missingDepsLookup,
    using: usingDepsLookup,
    invalidFiles: result.invalidFiles,
    invalidDirs: result.invalidDirs,
  };
}

export default ({
  rootDir,
  ignorer,
  importsMap,
  skipMissing,
  deps,
  devDeps,
  peerDeps,
  optionalDeps,
  parsers,
  detectors,
}) => {
  const allDeps = lodash.union(deps, devDeps);
  return checkDirectory({
    dir: rootDir,
    rootDir,
    ignorer,
    importsMap,
    deps: allDeps,
    parsers,
    detectors,
  }).then((result) =>
    buildResult({ result, deps, devDeps, peerDeps, optionalDeps, skipMissing }),
  );
};
