//! Finds unused dependencies of JavaScript projects, and unused files and exports.
//!
//! `project` follows the imports. The rest started as a port of
//! [depcheck](https://github.com/depcheck/depcheck), and knows where tools name
//! packages. A package is only unused if neither finds a use.

use std::path::Path;

mod check;
mod lockfile;
mod mentions;
mod options;
mod package;
mod parsers;
mod path;
mod project;
mod scan;
mod special;
mod toml;
mod value;
mod vue;

pub use check::{check, Report};
pub use options::Options;

pub const HELP: &str = "\
Usage: depclean [DIR] [OPTIONS]

Finds dependencies that nothing uses. Exits with 1 if there are any.

Options:
  --include TYPES    Report something else: unlisted, unresolved, files, exports,
                     types, or all
  --exclude TYPES    Leave something out
  --production       Only look at code for production, not at tests and tools
  --reporter json    Print JSON
  -c, --config FILE  The configuration, instead of knip.json
  -h, --help         Show this help
  -V, --version      Show the version

The options of depcheck, such as --json and --ignores, give its report.";

/// What depcheck exits with if there is an issue.
const DEPCHECK_ISSUE: u8 = 255;

/// What the two exit with if they can't do their work.
const DEPCHECK_FAILURE: u8 = 255;
const FAILURE: u8 = 2;

#[derive(Debug, Default, PartialEq)]
pub struct Output {
    pub report: String,
    /// What is good to know besides that, for the standard error output.
    pub notes: String,
    pub code: u8,
}

impl From<String> for Output {
    fn from(report: String) -> Self {
        Self {
            report,
            ..Self::default()
        }
    }
}

/// Where the report is shown.
#[derive(Clone, Copy, Debug, Default)]
pub struct Place<'p> {
    /// The directory of the repository in a workflow of GitHub, which shows issues
    /// next to the code.
    pub repository: Option<&'p str>,
    pub has_colors: bool,
}

/// A message, and the exit code.
type Failure = (String, u8);

/// Runs the command line interface.
pub fn run(args: &[String]) -> Result<Output, Failure> {
    run_in(args, Place::default())
}

/// The same with what the place can show.
pub fn run_in(args: &[String], place: Place) -> Result<Output, Failure> {
    let has = |names: [&str; 2]| args.iter().any(|arg| names.contains(&arg.as_str()));
    if has(["-h", "--help"]) {
        return Ok(Output::from(HELP.to_string()));
    }
    if has(["-V", "--version"]) {
        return Ok(Output::from(env!("CARGO_PKG_VERSION").to_string()));
    }
    match options::is_for_depcheck(args) {
        Ok(true) => run_as_depcheck(args).map_err(|error| (error, DEPCHECK_FAILURE)),
        Ok(false) => project::run(args, place).map_err(|error| (error, FAILURE)),
        Err(error) => Err((error, FAILURE)),
    }
}

/// Gives the report of depcheck, with its options.
fn run_as_depcheck(args: &[String]) -> Result<Output, String> {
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
    Ok(Output {
        code,
        ..Output::from(format_report(&report, &options, &root))
    })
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
