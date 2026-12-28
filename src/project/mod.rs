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
    color::Colors,
    config::{Mode, Workspace},
    files::Report,
    issues::{Settings, DEPENDENCIES, EXPORTS},
};

use crate::{package::read_json, path, Output, Place};

mod args;
mod calls;
mod catalog;
mod color;
mod commands;
mod comments;
mod compilers;
mod config;
mod cycles;
mod decorators;
mod dependencies;
mod entries;
mod exports;
mod files;
mod follow;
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
mod mocks;
mod packages;
mod pino;
mod published;
mod remove;
mod report;
mod resolve;
mod scripts;
mod shell;
mod tools;
mod tsconfig;
mod uses;
mod validate;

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
        "--no-config-hints",
        "--no-exit-code",
        "--no-tag-hints",
        "--production",
        "--reporter",
        "--strict",
        "--tags",
    ];
    NAMES.contains(&arg.split('=').next().unwrap_or(arg))
}

#[derive(Default, Clone, Copy)]
enum Format {
    #[default]
    Text,
    Json,
    /// Everything that is known, for tests.
    Details,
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
    format: Format,
    has_exit_code: bool,
    has_config_hints: bool,
    has_tag_hints: bool,
}

/// Returns what to print, and the exit code.
pub fn run(args: &[String], place: Place) -> Result<Output, String> {
    let mut options = Options {
        dir: ".".to_string(),
        has_exit_code: true,
        has_config_hints: true,
        has_tag_hints: true,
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
                options.format = match value()?.as_str() {
                    "json" => Format::Json,
                    "details" => Format::Details,
                    "symbols" => Format::Text,
                    name => return Err(format!("Unknown reporter: {name}")),
                }
            }
            "--no-exit-code" => options.has_exit_code = false,
            "--no-config-hints" => options.has_config_hints = false,
            "--no-tag-hints" => options.has_tag_hints = false,
            _ if name.starts_with('-') => return Err(format!("Unknown option: {name}")),
            _ => options.dir = arg.clone(),
        }
    }

    // Imports resolve to real paths, so the root has to be one.
    let root = fs::canonicalize(&options.dir)
        .map_err(|error| format!("Unable to open {} ({error})", options.dir))?;
    let root = path::join("", &path::to_text(&root));
    let manifest = Path::new(&root).join("package.json");
    let problem = if manifest.exists() { "read" } else { "find" };
    let manifest = read_json(&manifest)
        .map_err(|error| format!("Unable to {problem} package.json ({error})"))?;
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
    let mut is_failure = kinds.any(|kind| settings.severity(kind) == "error");
    let mut notes = Vec::new();
    if let Format::Text = options.format {
        // What is of no use in production can be there for the rest.
        let has_config_hints = options.has_config_hints && !config.mode.is_production();
        let is_wanted = |key: &str| config.get(key) == Some(&Value::Bool(true));
        let hints = has_config_hints.then(|| hints::describe(&report, &settings, &config.place));
        if let Some(text) = hints.flatten() {
            is_failure |= is_wanted("treatConfigHintsAsErrors");
            notes.push(text);
        }
        let tags = options.has_tag_hints.then(|| hints::describe_tags(&report));
        if let Some(text) = tags.flatten() {
            is_failure |= is_wanted("treatTagHintsAsErrors");
            notes.push(text);
        }
    }
    let output = match options.format {
        Format::Json => report::to_json(&report, &settings),
        Format::Details => to_details(&report, &settings, &workspaces),
        Format::Text => {
            // What production doesn't need can be there for the rest.
            let commands = match config.mode.is_production() {
                true => Vec::new(),
                false => remove::find_commands(&root, &options.dir, &workspaces, &report.issues),
            };
            let scripts = remove::find_scripts(&root, &report.issues);
            let mut text = report::to_text(
                &report,
                &config,
                &commands,
                &scripts,
                Colors(place.has_colors),
            );
            if let Some(repository) = place.repository {
                let repository = path::join("", &path::to_text(Path::new(repository)));
                text += &report::to_annotations(&report, &settings, &root, &repository);
            }
            text
        }
    };
    Ok(Output {
        report: output,
        notes: notes.join("\n"),
        code: (is_failure && options.has_exit_code).into(),
    })
}

fn to_details(report: &Report, settings: &Settings, workspaces: &[Workspace]) -> String {
    let mut issues: BTreeMap<&str, BTreeMap<&str, Vec<Value>>> = BTreeMap::new();
    let mut counters = BTreeMap::new();
    for issue in &report.issues {
        let files = issues.entry(issue.kind).or_default();
        let mut value = issue.to_details();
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
