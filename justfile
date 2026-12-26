alias b := build
alias t := test

build:
  cargo build --release

# depcheck's own tests against the binary: `just test`, or `just test jest`
test *names: build
  cd packages/reference && npm run -s test:rust -- {{names}}

# Whole projects against the reference: `just compare`, or `just compare <dir>`
compare *dirs: build
  cd packages/reference && npm run -s build && npm run -s compare -- {{dirs}}

# What changes for real projects since another build: `just changes <binary> <dir>...`
changes old +dirs: build
  scripts/changes.sh {{old}} target/release/depclean {{dirs}}

# Runs depcheck's and Knip's test cases, and writes which ones pass to
# COMPATIBILITY.md and the README. `just compat --check` only compares.
compat *args: build
  cd packages/reference && npm run -s compat -- {{args}}

# Everything. Needs `npm ci --ignore-scripts` in packages/reference.
verify: build
  cargo fmt --check
  cargo clippy --all-targets -- -D warnings
  cargo test
  typos
  cd packages/reference && npm test
  just test
  just compare
  just compat --check
