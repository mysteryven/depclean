# Contributing

[ARCHITECTURE.md](./ARCHITECTURE.md) says how depclean works, and where to change what.

```sh
# We use just: https://github.com/casey/just
git submodule update --init   # Knip, for its tests and fixtures
(cd packages/reference && npm ci --ignore-scripts)   # depcheck and Knip, the references

just build
just test jest   # one of depcheck's suites against the binary
just compat      # update COMPATIBILITY.md and the pass rates in the README
just changes old-depclean ~/a ~/b   # what differs for real projects since another build
just verify      # everything
```
