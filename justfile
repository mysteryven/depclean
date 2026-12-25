alias b := build
alias t := test

build:
  cargo build --release

# depcheck's own tests against the binary: `just test`, or `just test jest`
test *names: build
  cd packages/depclean && npm run -s test:rust -- {{names}}

# Whole projects against the reference: `just compare`, or `just compare <dir>`
compare *dirs: build
  cd packages/depclean && npm run -s build && npm run -s compare -- {{dirs}}

# Everything. Needs `npm ci --ignore-scripts` in packages/depclean.
verify: build
  cargo fmt --check
  cargo clippy --all-targets -- -D warnings
  cargo test
  typos
  cd packages/depclean && npm test
  just test
  just compare
