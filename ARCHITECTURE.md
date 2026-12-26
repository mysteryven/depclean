# Architecture

depclean reports a package only if **two searches** both find no use of it.

1. **Following the code** (`src/project/`, started as a port of Knip). It starts at the entries of each workspace, follows the imports, and reads scripts and the configuration of known tools.
2. **Looking for names** (`src/check.rs`, `src/mentions/`, `src/scan.rs`, started as a port of depcheck). It looks for the names of the packages that are left in configuration files, scripts, CI, styles and strings.

The second one is there against false reports: a tool that nothing here knows still names its packages somewhere.

## From start to end

`main.rs` calls `lib.rs`, which calls `project::run`:

| Step | Where |
| --- | --- |
| Read the options, the configuration and the workspaces | `project/mod.rs`, `config.rs`, `validate.rs` |
| List the files, without those that Git ignores | `project/entries.rs` (`list_files`) |
| Find what scripts and the configuration of tools use | `project/tools/`, `project/commands/` |
| Follow the imports from the entries | `project/follow.rs` (`Follower`), `imports.rs`, `resolve.rs` |
| Count the packages that used ones need, such as peer dependencies | `project/packages.rs` (`credit_implied`) |
| Look for the names of the ones that are left | `project/uses.rs`, then `check.rs` and `mentions/` |
| Report | `project/issues.rs`, `project/report.rs` |

With an option of depcheck, such as `--json`, `lib.rs` only runs `check.rs`, and prints depcheck's report.

## Where to change something

- **A tool isn't known:** add a row to `project/tools/table.rs`. If its configuration needs more than that, add a function for it and call it in `project/tools/read.rs`. There is no plugin interface, only functions.
- **A program has special arguments:** `project/tools/arguments.rs`
- **A package needs another one, or has a command with another name:** `mentions/companions.rs` and `mentions/names.rs`. Installed packages and most lockfiles say so themselves.
- **Another language:** `project/compilers/`, which turns a file into its imports
- **Configuration written in JavaScript:** `value.rs`. It is never run, only the parts that are constant are evaluated.

## Tests

- `tests/unused.rs`: common kinds of projects with exactly the packages that are unused. **A wrong report needs a case here or in `tests/default.rs`, and so does a missed package.**
- The other files in `tests/`, and unit tests next to the code
- `packages/reference`: depcheck's code and tests, and the scripts that run its and Knip's test cases against the binary. This isn't part of the product.
