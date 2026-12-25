use serde_json::Value;

use super::File;

pub fn parse(file: &File) -> Vec<String> {
    if file.scripts.is_empty() {
        return Vec::new();
    }
    let is_used = |dep: &&String| {
        binaries(dep, file)
            .iter()
            .any(|(command, path)| is_run(dep, command, path, file.scripts))
    };
    file.deps.iter().filter(is_used).cloned().collect()
}

/// The commands a package provides, with their paths.
fn binaries(dep: &str, file: &File) -> Vec<(String, String)> {
    let Some(package) = file.packages.find(dep, file.root) else {
        return Vec::new();
    };
    match package.manifest.get("bin") {
        // `@a/b` provides the command `b`.
        Some(Value::String(path)) => {
            let command = dep.rsplit('/').next().unwrap_or(dep);
            vec![(command.to_string(), path.clone())]
        }
        Some(Value::Object(commands)) => commands
            .iter()
            .filter_map(|(command, path)| Some((command.clone(), path.as_str()?.to_string())))
            .collect(),
        _ => Vec::new(),
    }
}

fn is_run(dep: &str, command: &str, path: &str, scripts: &[String]) -> bool {
    let path = path.strip_prefix("./").unwrap_or(path);
    let path = format!("node_modules/{dep}/{path}");
    let features = [
        format!(" {command} "),
        format!(" --require {command} "),
        format!(" --require {command}/register "),
        format!(" -r {command} "),
        format!(" -r {command}/register "),
        format!(" $(npm bin)/{command} "),
        format!(" node_modules/.bin/{command} "),
        format!(" ./node_modules/.bin/{command} "),
        format!(" {path} "),
        format!(" ./{path} "),
    ];
    scripts.iter().any(|script| {
        let script = format!(" {script} ");
        features.iter().any(|feature| script.contains(feature))
    })
}
