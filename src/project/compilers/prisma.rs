//! Finds the packages of the generators in a Prisma schema.

use std::sync::LazyLock;

use regex::Regex;

pub fn compile(text: &str, has_client: bool) -> String {
    static GENERATOR: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?m)^[ \t]*generator\s+\w+\s*\{([^}]*)\}").unwrap());
    static PROVIDER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?m)^\s*provider\s*=\s*"([^"]+)""#).unwrap());
    let imports = GENERATOR.captures_iter(text).filter_map(|generator| {
        let provider = PROVIDER.captures(generator.get(1)?.as_str())?;
        match &provider[1] {
            "prisma-client" => None,
            "prisma-client-js" => has_client.then(|| "import '@prisma/client';".to_string()),
            // A command.
            provider if provider.contains(' ') => Some(format!("$`{provider}`;")),
            provider => Some(format!("import '{provider}';")),
        }
    });
    imports.collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_generators() {
        let schema = "generator a {\n  provider = \"prisma-client-js\"\n}
generator b {\n  provider = \"prisma-client\"\n}\ngenerator c {\n  provider = \"c\"\n}";
        assert_eq!(
            compile(schema, true),
            "import '@prisma/client';\nimport 'c';"
        );
        assert_eq!(compile(schema, false), "import 'c';");
    }
}
