use std::path::Path;

use serde_json::Value;

use super::{runs, Input, Plugin, Project};
use crate::project::{inputs::Kind, shell::Word};

/// See https://bun.sh/docs/cli/test. Its `bunfig.toml` isn't read.
pub const PLUGIN: Plugin = Plugin {
    name: "bun",
    is_enabled: Some(|project| {
        let mut locks = ["bun.lock", "bun.lockb"].into_iter();
        locks.any(|lock| Path::new(project.dir).join(lock).is_file()) || has_tests(project.manifest)
    }),
    resolve: Some(resolve),
    ..super::PLUGIN
};

const TESTS: &str = "**/*{.,_}{test,spec}.{js,jsx,ts,tsx,mjs,cjs,mts,cts}";

fn has_tests(manifest: &Value) -> bool {
    runs(manifest, &|binary: &str, words: &[Word]| {
        let mut words = words.iter().map(|word| word.value.as_str());
        binary == "bun"
            && words.find(|word| !word.starts_with('-') && *word != "bun") == Some("test")
    })
}

fn resolve(project: &Project) -> Vec<Input> {
    let mut inputs = vec![Input::new(Kind::Ignore("ignoreDependencies"), "bun")];
    if project.dir != project.root && has_tests(project.root_manifest) {
        inputs.push(Input::entry(TESTS));
    }
    inputs
}
