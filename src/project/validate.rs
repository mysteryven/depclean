//! Checks the configuration, so that a mistake in it doesn't go unnoticed.

use serde_json::{Map, Value};

use super::{issues::KINDS, tools};

/// Knip has these without any settings that matter here.
const OTHER_TOOLS: &[&str] = &[
    "astro-markdoc",
    "c8",
    "catalyst",
    "dotenv",
    "env",
    "env-cmd",
    "fast",
    "firebase",
    "laravel-vite-plugin",
    "lit",
    "marko",
    "mdx",
    "node-test-runner",
    "oxc-node",
    "retry-cli",
    "start-server-and-test",
    "tanstack-start",
    "ts-node-dev",
    "vite-node",
    "vite-plugin-pages",
    "vite-plugin-vue-layouts-next",
];

/// What a setting has to be.
#[derive(Clone, Copy)]
enum Kind {
    Any,
    Boolean,
    Text,
    Severity,
    IssueType,
    /// A text, or a list of them.
    Glob,
    List(&'static Kind),
    /// An object with any keys.
    Record(&'static Kind),
    /// One with a key for types of issues.
    Rules,
    /// One with these keys.
    Object(&'static [(&'static str, Kind)]),
    /// `true`, `false` or something else.
    Switch(&'static Kind),
    Workspace,
    Tool,
}

const TEXTS: Kind = Kind::List(&Kind::Text);

const SYMBOLS: Kind = Kind::Object(&[
    ("class", Kind::Boolean),
    ("enum", Kind::Boolean),
    ("function", Kind::Boolean),
    ("interface", Kind::Boolean),
    ("member", Kind::Boolean),
    ("type", Kind::Boolean),
    ("variable", Kind::Boolean),
]);

const WORKSPACE: &[(&str, Kind)] = &[
    ("entry", Kind::Glob),
    ("ignore", Kind::Glob),
    ("ignoreBinaries", TEXTS),
    ("ignoreDependencies", TEXTS),
    ("ignoreExportsUsedInFile", Kind::Switch(&SYMBOLS)),
    ("ignoreFiles", Kind::Glob),
    ("ignoreGlobalBinaries", Kind::Boolean),
    ("ignoreIssues", Kind::Record(&Kind::List(&Kind::IssueType))),
    ("ignoreMembers", TEXTS),
    ("ignoreUnresolved", TEXTS),
    ("includeEntryExports", Kind::Boolean),
    ("includeSubpathExports", Kind::Boolean),
    ("paths", Kind::Record(&TEXTS)),
    ("project", Kind::Glob),
];

const ROOT: &[(&str, Kind)] = &[
    ("$schema", Kind::Text),
    ("asyncCompilers", Kind::Any),
    ("compilers", Kind::Any),
    (
        "cycles",
        Kind::Object(&[
            ("allow", Kind::List(&TEXTS)),
            ("dynamicImports", Kind::Boolean),
        ]),
    ),
    ("exclude", Kind::List(&Kind::IssueType)),
    ("ignoreWorkspaces", TEXTS),
    ("include", Kind::List(&Kind::IssueType)),
    ("preprocessor", Kind::Glob),
    ("preprocessorOptions", Kind::Any),
    ("rules", Kind::Rules),
    ("tags", TEXTS),
    ("treatConfigHintsAsErrors", Kind::Boolean),
    ("treatTagHintsAsErrors", Kind::Boolean),
    ("workspaces", Kind::Record(&Kind::Workspace)),
];

const TOOL: &[(&str, Kind)] = &[
    ("config", Kind::Glob),
    ("entry", Kind::Glob),
    ("project", Kind::Glob),
];

fn is_tool(name: &str) -> bool {
    OTHER_TOOLS.contains(&name) || tools::is_known(name)
}

/// Gives all mistakes, one per line.
pub fn check(config: &Map<String, Value>) -> Result<(), String> {
    let mut problems = Vec::new();
    check_keys(config, "", &mut problems, |key| {
        find(ROOT, key).or_else(|| of_workspace(key))
    });
    match problems.is_empty() {
        true => Ok(()),
        false => Err(problems.join("\n")),
    }
}

fn find(fields: &[(&str, Kind)], key: &str) -> Option<Kind> {
    let field = fields.iter().find(|(name, _)| *name == key);
    field.map(|(_, kind)| *kind)
}

fn of_workspace(key: &str) -> Option<Kind> {
    find(WORKSPACE, key).or_else(|| is_tool(key).then_some(Kind::Tool))
}

fn problem(details: &[(&str, &str)]) -> String {
    let details = details.iter().filter(|(_, text)| !text.is_empty());
    let details: Vec<String> = details
        .map(|(name, text)| format!("{name}: {text}"))
        .collect();
    format!("ERROR: Invalid input ({})", details.join(", "))
}

fn check_keys(
    object: &Map<String, Value>,
    path: &str,
    problems: &mut Vec<String>,
    find: impl Fn(&str) -> Option<Kind>,
) {
    let mut unknown = Vec::new();
    for (key, value) in object {
        match find(key) {
            Some(kind) => check_value(value, kind, &at(path, key), problems),
            None => unknown.push(key.as_str()),
        }
    }
    if !unknown.is_empty() {
        let keys = unknown.join(", ");
        problems.push(problem(&[("location", path), ("unrecognized_keys", &keys)]));
    }
}

fn at(path: &str, key: &str) -> String {
    match path {
        "" => key.to_string(),
        path => format!("{path}.{key}"),
    }
}

fn check_value(value: &Value, kind: Kind, path: &str, problems: &mut Vec<String>) {
    let expected = match (kind, value) {
        (Kind::Any, _)
        | (Kind::Boolean | Kind::Switch(_) | Kind::Tool, Value::Bool(_))
        | (Kind::Text | Kind::Glob | Kind::Tool, Value::String(_)) => return,
        (Kind::Severity, Value::String(text))
            if matches!(text.as_str(), "error" | "warn" | "off") =>
        {
            return
        }
        (Kind::IssueType, Value::String(text)) if is_issue_type(text) => return,
        (Kind::Glob | Kind::Tool, Value::Array(_)) => {
            return check_value(value, TEXTS, path, problems);
        }
        (Kind::List(item), Value::Array(items)) => {
            for (index, value) in items.iter().enumerate() {
                check_value(value, *item, &at(path, &index.to_string()), problems);
            }
            return;
        }
        (Kind::Record(item), Value::Object(object)) => {
            return check_keys(object, path, problems, |_| Some(*item));
        }
        (Kind::Rules, Value::Object(object)) => {
            return check_keys(object, path, problems, |key| {
                is_issue_type(key).then_some(Kind::Severity)
            });
        }
        (Kind::Object(fields), Value::Object(object)) => {
            return check_keys(object, path, problems, |key| find(fields, key));
        }
        (Kind::Workspace, Value::Object(object)) => {
            return check_keys(object, path, problems, of_workspace);
        }
        (Kind::Tool, Value::Object(object)) => {
            // Other keys are for the tool itself.
            return check_keys(object, path, problems, |key| {
                find(TOOL, key).or(Some(Kind::Any))
            });
        }
        (Kind::Switch(other), _) => return check_value(value, *other, path, problems),
        (Kind::Boolean, _) => "boolean",
        (Kind::Text, _) => "string",
        (Kind::Glob | Kind::List(_) | Kind::Tool, _) => "array",
        (Kind::Record(_) | Kind::Rules, _) => "record",
        (Kind::Object(_) | Kind::Workspace, _) => "object",
        (Kind::Severity, _) => "error, warn or off",
        (Kind::IssueType, _) => "a type of issue",
    };
    problems.push(problem(&[("location", path), ("expected", expected)]));
}

fn is_issue_type(name: &str) -> bool {
    KINDS.iter().any(|(kind, _)| *kind == name)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn finds_mistakes() {
        let cases = [
            (
                json!({ "ignoreDependencies": ["a", "/b/"], "vite": false }),
                "",
            ),
            (
                json!({ "eslint": { "config": "a.js", "other": 1 }, "rules": { "files": "off" } }),
                "",
            ),
            (
                json!({ "workspaces": { "a": { "entry": "b.js", "ignoreExportsUsedInFile": { "type": true } } } }),
                "",
            ),
            (
                json!({ "ignoreDependency": ["a"] }),
                "unrecognized_keys: ignoreDependency",
            ),
            (
                json!({ "ignoreDependencies": "a" }),
                "location: ignoreDependencies, expected: array",
            ),
            (
                json!({ "rules": { "files": "no" } }),
                "location: rules.files, expected: error, warn or off",
            ),
            (
                json!({ "include": ["file"] }),
                "location: include.0, expected: a type of issue",
            ),
            (
                json!({ "workspaces": { "a": { "tags": [] } } }),
                "location: workspaces.a, unrecognized_keys: tags",
            ),
        ];
        for (config, expected) in cases {
            let expected = match expected {
                "" => Ok(()),
                text => Err(format!("ERROR: Invalid input ({text})")),
            };
            assert_eq!(check(config.as_object().unwrap()), expected, "{config}");
        }
    }
}
