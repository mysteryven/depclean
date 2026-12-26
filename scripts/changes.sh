#!/usr/bin/env bash
# Shows what a change does to the reports of real projects:
#   scripts/changes.sh <old binary> <new binary> <directory of a project>...
# Nothing of the projects is run. Fails if there is a difference, so that each
# one gets a look: a new report has to be right.
set -u

if [ $# -lt 3 ] || [ ! -x "$1" ] || [ ! -x "$2" ]; then
  echo "usage: changes.sh <old binary> <new binary> <directory of a project>..." >&2
  exit 2
fi
old=$1 new=$2
shift 2
out=$(mktemp -d)
trap 'rm -r "$out"' EXIT

changed=0
for dir in "$@"; do
  [ -f "$dir/package.json" ] || { echo "$dir has no package.json" >&2; exit 2; }
  for mode in "" "--production" "--include all"; do
    # shellcheck disable=SC2086 # The mode can be two arguments, or none.
    "$old" "$dir" $mode >"$out/old" 2>&1
    echo "exit code $?" >>"$out/old"
    # shellcheck disable=SC2086
    "$new" "$dir" $mode >"$out/new" 2>&1
    echo "exit code $?" >>"$out/new"
    if ! diff "$out/old" "$out/new" >"$out/diff"; then
      changed=$((changed + 1))
      echo "== $dir $mode"
      grep '^[<>]' "$out/diff"
    fi
  done
done
echo "compared $# projects, $changed reports changed"
[ $changed -eq 0 ]
