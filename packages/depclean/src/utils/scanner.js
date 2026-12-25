import path from 'path';
import { availableDetectors, availableParsers } from '../constants';

const { Scanner } = require(path.resolve(__dirname, '../../depclean.node'));

function getDetectorNames(detectors) {
  return detectors.map((detector) =>
    Object.keys(availableDetectors).find(
      (name) => availableDetectors[name] === detector,
    ),
  );
}

// Returns a function that finds the specifiers used by a file with the native
// scanner. It gives null when the file has to go through its JS parser and the
// detectors instead: for other languages, custom parsers or detectors, and code
// that Babel may treat differently.
export default function createScanner(deps, detectors) {
  let scanner;
  try {
    scanner = new Scanner(deps, getDetectorNames(detectors));
  } catch (error) {
    return async () => null; // a detector without native counterpart
  }

  return async (filename, parser) => {
    if (parser === availableParsers.jsx) return scanner.scan(filename, 'jsx');
    if (parser === availableParsers.typescript) {
      return scanner.scan(filename, 'typescript');
    }
    if (parser === availableParsers.vue) return scanner.scan(filename, 'vue');
    return null;
  };
}
