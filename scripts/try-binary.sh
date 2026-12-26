#!/usr/bin/env bash
# Runs a binary on a small project with workspaces, to see that it works on this
# system: scripts/try-binary.sh <binary>
set -euo pipefail

binary=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
dir=$(mktemp -d)
cd "$dir"
mkdir -p packages/a/src
cat > package.json << 'EOF'
{
  "workspaces": ["packages/*"],
  "scripts": { "build": "tsc" },
  "devDependencies": {
    "typescript": "1",
    "unused-tool": "1"
  }
}
EOF
cat > packages/a/package.json << 'EOF'
{
  "name": "a",
  "main": "src/index.ts",
  "dependencies": {
    "used": "1",
    "unused": "1"
  }
}
EOF
echo "import './b';" > packages/a/src/index.ts
echo "import 'used';" > packages/a/src/b.ts
echo "" > packages/a/src/c.ts

# In a workflow of GitHub, the report has other lines too.
unset GITHUB_ACTIONS
"$binary" --version
status=0
output=$("$binary" --include dependencies,files) || status=$?
echo "$output"
[ "$status" -eq 1 ]
grep -qF "unused  packages/a/package.json:6:6" <<< "$output"
grep -qF "unused-tool  package.json:6:6" <<< "$output"
grep -qF "packages/a/src/c.ts" <<< "$output"
[ "$(grep -c "package.json:[0-9]" <<< "$output")" -eq 2 ]
[ "$(grep -c "\.ts" <<< "$output")" -eq 1 ]
echo "it works"
