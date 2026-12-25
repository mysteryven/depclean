//! Finds unused and missing dependencies of JavaScript projects, and unused
//! files and exports.
//!
//! `project` follows the imports. The rest started as a port of
//! [depcheck](https://github.com/depcheck/depcheck), and knows where tools name
//! packages. A package is only unused if neither finds a use.

use std::path::Path;

mod check;
mod mentions;
mod options;
mod package;
mod parsers;
mod project;
mod scan;
mod special;
mod value;
mod vue;

pub use check::{check, Report};
pub use options::Options;

pub const HELP: &str = "\
Usage: depclean [DIR] [OPTIONS]

Finds unused dependencies, packages that package.json doesn't list, and imports
of files that don't exist.

Options:
  --directory DIR    The project (default: the current directory)
  --include TYPES    What to report instead, such as files,exports,types, or all
  --exclude TYPES    What to leave out
  --production       Only look at code for production, not at tests and tools
  --reporter json    Print JSON
  -c, --config FILE  The configuration, instead of knip.json
  -h, --help         Show this help
  -V, --version      Show the version

The options of depcheck, such as --json and --ignores, give its report.";

/// What depcheck exits with if there is an issue.
const DEPCHECK_ISSUE: u8 = 255;

/// Runs the command line interface. Returns what to print, and the exit code.
pub fn run(args: &[String]) -> Result<(String, u8), String> {
    let has = |names: [&str; 2]| args.iter().any(|arg| names.contains(&arg.as_str()));
    if has(["-h", "--help"]) {
        return Ok((HELP.to_string(), 0));
    }
    if has(["-V", "--version"]) {
        return Ok((env!("CARGO_PKG_VERSION").to_string(), 0));
    }
    match options::is_for_depcheck(args)? {
        true => run_as_depcheck(args),
        false => project::run(args),
    }
}

/// Gives the report of depcheck, with its options.
fn run_as_depcheck(args: &[String]) -> Result<(String, u8), String> {
    let options = Options::read(args)?;
    let dir = &options.dir;
    let root = std::path::absolute(dir).map_err(|error| error.to_string())?;
    if !root.exists() {
        return Err(format!("Path {dir} does not exist"));
    }
    if !root.join("package.json").exists() {
        return Err(format!("Path {dir} does not contain a package.json file"));
    }
    let report = check(&root, &options)?;
    let code = if report.has_issue() {
        DEPCHECK_ISSUE
    } else {
        0
    };
    Ok((format_report(&report, &options, &root), code))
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
