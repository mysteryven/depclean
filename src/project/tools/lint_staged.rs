//! See https://github.com/lint-staged/lint-staged#configuration.

use serde_json::Value;

use super::{ConfigFile, Input};
use crate::value::strings;

pub fn resolve(config: &Value, file: &ConfigFile) -> Vec<Input> {
    let globs = config.as_object().into_iter().flatten();
    // Others are for notes.
    let globs = globs.filter(|(glob, _)| !glob.starts_with('_') && !file.project.is_production);
    file.commands(globs.flat_map(|(_, commands)| strings(Some(commands))))
}
