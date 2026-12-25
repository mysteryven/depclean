//! Finds unused files, exports and dependencies of a project by following its
//! imports. This is a port of parts of [Knip](https://knip.dev), which is under
//! the ISC license:
//!
//! Copyright 2022-2026 Lars Kappert
//!
//! Permission to use, copy, modify, and/or distribute this software for any
//! purpose with or without fee is hereby granted, provided that the above
//! copyright notice and this permission notice appear in all copies.

use std::{collections::BTreeMap, fs, path::Path};

use serde_json::{json, Value};

use self::{
    config::{Mode, Workspace},
    files::Report,
    issues::{Issue, Settings, DEPENDENCIES, EXPORTS, KINDS},
};

use crate::package::read_json;

mod args;
mod calls;
mod catalog;
mod commands;
mod comments;
mod compilers;
mod config;
mod cycles;
mod exports;
mod files;
mod gitignore;
mod glob;
mod graph;
mod hints;
mod ignores;
mod imports;
mod inputs;
mod issues;
mod lines;
mod manifest;
mod packages;
mod path;
mod plugins;
mod published;
mod resolve;
mod scripts;
mod shell;
mod tsconfig;
mod uses;

/// Whether this is an option of `run`, with or without its value.
pub fn has_option(arg: &str) -> bool {
    const NAMES: &[&str] = &[
        "--cycles",
        "--dependencies",
        "--exclude",
        "--exports",
        "--files",
        "--include",
        "--include-entry-exports",
        "--include-subpath-exports",
        "--no-exit-code",
        "--production",
        "--reporter",
        "--strict",
        "--tags",
    ];
    NAMES.contains(&arg.split('=').next().unwrap_or(arg))
}

#[derive(Default)]
struct Options {
    dir: String,
    config: Option<String>,
    include: Vec<String>,
    exclude: Vec<String>,
    tags: Vec<String>,
    includes_entries: bool,
    reports_subpaths: bool,
    mode: Mode,
    is_json: bool,
    has_exit_code: bool,
}

/// Returns what to print, and the exit code.
pub fn run(args: &[String]) -> Result<(String, u8), String> {
    let mut options = Options {
        dir: ".".to_string(),
        has_exit_code: true,
        ..Options::default()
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
            "--directory" => options.dir = value()?,
            "-c" | "--config" => options.config = Some(value()?),
            "--files" | "--cycles" => options.include.push(name[2..].to_string()),
            "--dependencies" => options.include.extend(DEPENDENCIES.map(String::from)),
            "--exports" => options.include.extend(EXPORTS.map(String::from)),
            "--include" => options.include.push(value()?),
            "--exclude" => options.exclude.push(value()?),
            "--tags" => options.tags.push(value()?),
            "--include-entry-exports" => options.includes_entries = true,
            "--include-subpath-exports" => options.reports_subpaths = true,
            "--production" if options.mode.is_strict() => {}
            "--production" => options.mode = Mode::Production,
            "--strict" => options.mode = Mode::Strict,
            "--reporter" => {
                options.is_json = match value()?.as_str() {
                    "json" => true,
                    "symbols" => false,
                    name => return Err(format!("Unknown reporter: {name}")),
                }
            }
            "--no-exit-code" => options.has_exit_code = false,
            _ if name.starts_with('-') => return Err(format!("Unknown option: {name}")),
            _ => options.dir = arg.clone(),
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
    let config = config::Config::read(&root, &manifest, options.config.as_deref(), options.mode)?;
    let (workspaces, names) = config.workspaces(&root, manifest, options.reports_subpaths);
    let Options {
        include,
        exclude,
        tags,
        includes_entries,
        ..
    } = &options;
    let settings = Settings::new(&config, include, exclude, tags, *includes_entries)?;
    // This is about the same packages, whatever the report looks like.
    let ours = crate::Options::read(std::slice::from_ref(&root))?;
    let report = files::find_issues(&root, &config, &workspaces, &names, &settings, &ours)?;
    let mut kinds = report.issues.iter().map(|issue| issue.kind);
    let has_issue = kinds.any(|kind| settings.severity(kind) == "error") && options.has_exit_code;
    let output = match options.is_json {
        true => to_json(&report, &settings, &workspaces),
        false => to_text(&report),
    };
    Ok((output, has_issue.into()))
}

fn to_json(report: &Report, settings: &Settings, workspaces: &[Workspace]) -> String {
    let mut issues: BTreeMap<&str, BTreeMap<&str, Vec<Value>>> = BTreeMap::new();
    let mut counters = BTreeMap::new();
    for issue in &report.issues {
        let files = issues.entry(issue.kind).or_default();
        let mut value = issue.to_json();
        value["severity"] = settings.severity(issue.kind).into();
        files.entry(&issue.file).or_default().push(value);
        *counters.entry(issue.kind).or_insert(0) += 1;
    }
    let files = counters.get("files").unwrap_or(&0);
    counters.insert("processed", report.analyzed + files);
    counters.insert("total", report.total);
    let included = workspaces.iter().filter(|workspace| workspace.is_included);
    let included: Vec<&str> = included.map(|workspace| workspace.name.as_str()).collect();
    let report = json!({
        "issues": issues,
        "counters": counters,
        "configurationHints": report.config_hints,
        "tagHints": report.tag_hints,
        "workspaces": included,
    });
    report.to_string()
}

fn to_text(report: &Report) -> String {
    let sections = KINDS.iter().filter_map(|(kind, title)| {
        let issues = report.issues.iter().filter(|issue| issue.kind == *kind);
        let lines = issues.map(|issue| {
            let Issue {
                file,
                symbol,
                position,
                ..
            } = issue;
            match *kind {
                "files" => file.clone(),
                _ => {
                    let name = match &issue.parent {
                        Some(parent) => format!("{parent}.{symbol}"),
                        None => symbol.clone(),
                    };
                    match position.line {
                        0 => format!("{name}  {file}"),
                        line => format!("{name}  {file}:{line}:{}", position.column),
                    }
                }
            }
        });
        let lines: Vec<String> = lines.collect();
        (!lines.is_empty()).then(|| format!("{title} ({})\n{}", lines.len(), lines.join("\n")))
    });
    sections.collect::<Vec<_>>().join("\n")
}
