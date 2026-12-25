use std::path::Path;

use serde_json::Value;

use super::{runs, Input, Project};
use crate::project::{inputs::Kind, shell::Word};

/// See https://bun.sh/docs/cli/test. Its `bunfig.toml` isn't read.
pub fn is_used(project: &Project) -> bool {
    let mut locks = ["bun.lock", "bun.lockb"].into_iter();
    locks.any(|lock| Path::new(project.dir).join(lock).is_file()) || has_tests(project.manifest)
}

const TESTS: &str = "**/*{.,_}{test,spec}.{js,jsx,ts,tsx,mjs,cjs,mts,cts}";

fn has_tests(manifest: &Value) -> bool {
    runs(manifest, &|binary: &str, words: &[Word]| {
        let mut words = words.iter().map(|word| word.value.as_str());
        binary == "bun"
            && words.find(|word| !word.starts_with('-') && *word != "bun") == Some("test")
    })
}

pub fn resolve(project: &Project) -> Vec<Input> {
    let mut inputs = vec![Input::new(Kind::Ignore("ignoreDependencies"), "bun")];
    if project.dir != project.root && has_tests(project.root_manifest) {
        inputs.push(Input::entry(TESTS));
    }
    inputs
}
