//! Finds unused files the way [Knip](https://knip.dev) does. This is a port of
//! parts of Knip, which is under the ISC license:
//!
//! Copyright 2022-2026 Lars Kappert
//!
//! Permission to use, copy, modify, and/or distribute this software for any
//! purpose with or without fee is hereby granted, provided that the above
//! copyright notice and this permission notice appear in all copies.

use std::{fs, path::Path};

use serde_json::json;

use crate::package::read_json;

// Reporting unused exports comes next.
mod comments;
mod config;
#[allow(dead_code)]
mod exports;
mod files;
mod glob;
#[allow(dead_code)]
mod imports;
mod path;
mod resolve;
mod tsconfig;

pub const HELP: &str = "Usage: depclean --knip [OPTIONS]

Finds unused files, with the configuration of Knip.

Options:
  --directory DIR          The project (default: the current directory)
  --reporter NAME          How to print the result: symbols (default) or json
  --no-exit-code           Always exit with 0
  -h, --help               Show this help";

struct Options {
    dir: String,
    is_json: bool,
    has_exit_code: bool,
}

/// Runs the command line interface. Returns what to print, and the exit code.
pub fn run(args: &[String]) -> Result<(String, u8), String> {
    let mut options = Options {
        dir: ".".to_string(),
        is_json: false,
        has_exit_code: true,
    };
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let (name, value) = match arg.split_once('=') {
            Some((name, value)) => (name, Some(value.to_string())),
            None => (arg.as_str(), None),
        };
        let mut value = || {
            let value = value.clone().or_else(|| args.next().cloned());
            value.ok_or_else(|| format!("{name} needs a value"))
        };
        match name {
            "-h" | "--help" => return Ok((HELP.to_string(), 0)),
            "--directory" => options.dir = value()?,
            "--reporter" => {
                options.is_json = match value()?.as_str() {
                    "json" => true,
                    "symbols" => false,
                    name => return Err(format!("Unknown reporter: {name}")),
                }
            }
            "--no-exit-code" => options.has_exit_code = false,
            _ => return Err(format!("Unknown option: {name}")),
        }
    }

    // Imports resolve to real paths, so the root has to be one.
    let root = fs::canonicalize(&options.dir)
        .map_err(|error| format!("Unable to open {} ({error})", options.dir))?;
    let root = path::to_text(&root);
    // Windows
    let root = root.strip_prefix("//?/").unwrap_or(&root);
    let root = path::join("", root);
    let manifest = read_json(&Path::new(&root).join("package.json"))
        .map_err(|error| format!("Unable to find package.json ({error})"))?;
    let config = config::Config::read(&root, &manifest)?;
    let workspaces = config.workspaces(&root, manifest);
    let files = files::find_unused(&root, &config, &workspaces);

    let output = if options.is_json {
        let count = files.unused.len();
        let counters = json!({
            "files": count,
            "processed": files.analyzed + count,
            "total": files.total,
        });
        json!({ "files": files.unused, "counters": counters }).to_string()
    } else if files.unused.is_empty() {
        String::new()
    } else {
        let title = format!("Unused files ({})", files.unused.len());
        [title, files.unused.join("\n")].join("\n")
    };
    let has_issue = !files.unused.is_empty() && options.has_exit_code;
    Ok((output, has_issue.into()))
}
