use std::path::Path;

use serde_json::Value;

use super::{runs, texts, vite::root_alias, ConfigFile, Input, Project};
use crate::project::{inputs::Kind, shell::Word};

/// See https://bun.sh/docs/cli/test.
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

/// See https://bun.sh/docs/runtime/bunfig.
pub fn read(config: &Value, _: &ConfigFile) -> Vec<Input> {
    let modules = [
        config.get("preload"),
        config.pointer("/serve/static/plugins"),
    ];
    let modules = modules.into_iter().flat_map(texts);
    let modules = modules.map(|name| Input::module(name).production());
    let for_tests = texts(config.pointer("/test/preload")).into_iter();
    modules.chain(for_tests.map(Input::module)).collect()
}

pub fn resolve(project: &Project) -> Vec<Input> {
    let mut inputs = vec![
        Input::new(Kind::Ignore("ignoreDependencies"), "bun"),
        // In pages.
        root_alias(project.dir, None),
    ];
    if project.dir != project.root && has_tests(project.root_manifest) {
        inputs.push(Input::entry(TESTS));
    }
    inputs
}
