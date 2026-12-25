//! Finds unused and missing dependencies of JavaScript projects. A port of
//! [depcheck](https://github.com/depcheck/depcheck).

use std::path::Path;

mod check;
mod mentions;
mod options;
mod package;
mod parsers;
pub mod project;
mod scan;
mod special;
mod value;
mod vue;

pub use check::{check, Report};
pub use options::{Command, Options, HELP};

/// Runs the command line interface. Returns what to print and whether there is
/// an issue.
pub fn run(args: &[String]) -> Result<(String, bool), String> {
    let options = match Options::read(args)? {
        Command::Help => return Ok((HELP.to_string(), false)),
        Command::Version => return Ok((env!("CARGO_PKG_VERSION").to_string(), false)),
        Command::Check(options) => options,
    };
    let dir = &options.dir;
    let root = std::path::absolute(dir).map_err(|error| error.to_string())?;
    if !root.exists() {
        return Err(format!("Path {dir} does not exist"));
    }
    if !root.join("package.json").exists() {
        return Err(format!("Path {dir} does not contain a package.json file"));
    }
    let report = check(&root, &options)?;
    Ok((format_report(&report, &options, &root), report.has_issue()))
}

fn format_report(report: &Report, options: &Options, root: &Path) -> String {
    if options.json {
        return report.to_json().to_string();
    }
    if !report.has_issue() {
        return if options.quiet {
            ""
        } else {
            "No depcheck issue"
        }
        .to_string();
    }
    let root = root.to_string_lossy();
    let missing = report.missing.iter().map(|(name, files)| {
        let file = files.get(0).and_then(|file| file.as_str()).unwrap_or("");
        match options.oneline {
            true => name.clone(),
            false => format!("{name}: {}", file.replacen(root.as_ref(), ".", 1)),
        }
    });
    let sections = [
        ("Unused dependencies", report.dependencies.clone()),
        ("Unused devDependencies", report.dev_dependencies.clone()),
        ("Missing dependencies", missing.collect()),
    ];
    let mut lines = Vec::new();
    for (caption, names) in sections {
        if names.is_empty() {
            continue;
        }
        lines.push(caption.to_string());
        if options.oneline {
            lines.push(names.join(" "));
        } else {
            lines.extend(names.iter().map(|name| format!("* {name}")));
        }
    }
    lines.join("\n")
}
