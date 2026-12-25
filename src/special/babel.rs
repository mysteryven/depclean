use serde_json::Value;

use super::File;

pub fn parse(file: &File) -> Vec<String> {
    let is_config = matches!(
        file.name,
        ".babelrc"
            | ".babelrc.js"
            | ".babelrc.cjs"
            | ".babelrc.json"
            | "babel.config.js"
            | "babel.config.cjs"
            | "babel.config.json"
    );
    let config = if is_config {
        file.config()
    } else {
        file.script_config("babel", &["--config-file"])
            .or_else(|| file.manifest?.get("babel").cloned())
    };
    let Some(config) = config else {
        return Vec::new();
    };
    let mut found = check(&config, file);
    if let Some(Value::Object(environments)) = config.get("env") {
        found.extend(environments.values().flat_map(|config| check(config, file)));
    }
    found
}

fn check(config: &Value, file: &File) -> Vec<String> {
    let presets = names(config.get("presets"));
    let plugins = names(config.get("plugins"));
    let mut found = Vec::new();
    for (names, prefix, scope) in [
        (&presets, "babel-preset-", None),
        (&presets, "preset-", Some("@babel")),
        (&plugins, "babel-plugin-", None),
        (&plugins, "plugin-", Some("@babel")),
    ] {
        let deps = file.deps.iter();
        found.extend(
            deps.filter(|dep| is_used(dep, names, prefix, scope))
                .cloned(),
        );
    }
    found.extend(react_transforms(config).filter(|name| file.has_dep(name)));
    found
}

/// Items are names or `[name, options]`.
fn names(items: Option<&Value>) -> Vec<&str> {
    let items = items.and_then(Value::as_array).into_iter().flatten();
    items
        .filter_map(|item| item.as_str().or_else(|| item.get(0)?.as_str()))
        .collect()
}

/// Whether one of the names stands for the package. `a` can be `babel-plugin-a`,
/// `@b/a` can be `@b/babel-plugin-a` or `@babel/plugin-a`, and `@b` can be
/// `@b/babel-plugin`.
fn is_used(dep: &str, names: &[&str], prefix: &str, scope: Option<&str>) -> bool {
    let is_named = |dep: &str| names.iter().any(|name| name.starts_with(dep));
    if is_named(dep) {
        return true;
    }
    let own_scope = dep.split_once('/').map(|(scope, _)| scope);
    let scope = scope.or(own_scope.filter(|scope| scope.starts_with('@')));
    let name = match scope {
        Some(scope) => dep
            .strip_prefix(scope)
            .and_then(|dep| dep.strip_prefix('/')),
        None => Some(dep),
    };
    let Some(name) = name else {
        return false;
    };
    if name == prefix.trim_end_matches('-') {
        // Without a name, the scope alone refers to it.
        return scope.is_none_or(is_named);
    }
    let Some(short) = name.strip_prefix(prefix) else {
        return false;
    };
    match scope {
        Some(scope) => is_named(&format!("{scope}/{short}")),
        None => is_named(short),
    }
}

/// `babel-plugin-react-transform` has plugins of its own.
fn react_transforms(config: &Value) -> impl Iterator<Item = String> + '_ {
    let plugins = config.get("plugins").and_then(Value::as_array);
    let transforms = plugins.into_iter().flatten().filter_map(|plugin| {
        let name = plugin.get(0)?.as_str()?;
        matches!(name, "react-transform" | "babel-plugin-react-transform")
            .then(|| plugin.get(1)?.get("transforms")?.as_array())?
    });
    transforms
        .flatten()
        .filter_map(|transform| transform.get("transform")?.as_str())
        .map(String::from)
}
