use super::{runs, Input, Project};
use crate::project::shell::Word;

/// See https://nodejs.org/api/test.html#running-tests-from-the-command-line.
pub const TESTS: &[&str] = &[
    "**/*{.,-,_}test.{cjs,mjs,js,cts,mts,ts}",
    "**/test-*.{cjs,mjs,js,cts,mts,ts}",
    "**/test.{cjs,mjs,js,cts,mts,ts}",
    "**/test/**/*.{cjs,mjs,js,cts,mts,ts}",
];

pub fn is_used(_: &Project) -> bool {
    true
}

pub fn resolve(project: &Project) -> Vec<Input> {
    let mut inputs = vec![Input::entry("server.js").production()];
    let is_test = |binary: &str, words: &[Word]| {
        matches!(binary, "node" | "nub" | "oxnode")
            && words.iter().any(|word| word.value == "--test")
    };
    if project.runs(&is_test) || runs(project.root_manifest, &is_test) {
        inputs.extend(TESTS.iter().map(|pattern| Input::entry(*pattern)));
    }
    inputs
}
