function collect(ast, visited, nodes) {
  if (!ast) return;
  if (Array.isArray(ast)) {
    for (let i = 0; i < ast.length; i += 1) collect(ast[i], visited, nodes);
    return;
  }
  if (typeof ast !== 'object' || !ast.type || visited.has(ast)) return;

  visited.add(ast);
  const keys = Object.keys(ast);
  for (let i = 0; i < keys.length; i += 1) {
    const key = keys[i];
    if (key !== 'tokens' && key !== 'comments') {
      const value = ast[key];
      // Most properties are primitives: skip them without a call.
      if (typeof value === 'object') collect(value, visited, nodes);
    }
  }
  nodes.push(ast);
}

// Lists every node of the AST, children before their parent.
export default function getNodes(ast) {
  const nodes = [];
  collect(ast, new Set(), nodes);
  return nodes;
}
