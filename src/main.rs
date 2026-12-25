use std::{
    env,
    io::{self, IsTerminal, Write},
    process::ExitCode,
};

fn main() -> ExitCode {
    // The parser is recursive, so give deeply nested code more room than the
    // 2 MiB default. Only the part that gets used takes up memory.
    let pool = rayon::ThreadPoolBuilder::new()
        .stack_size(256 * 1024 * 1024)
        .build();
    let args: Vec<String> = env::args().skip(1).collect();
    let repository = repository_on_github();
    let result = pool
        .map_err(|error| (error.to_string(), 2))
        .and_then(|pool| pool.install(|| depclean::run_on_github(&args, repository.as_deref())));
    match result {
        Ok(output) => {
            // Nothing is left to do if the reader is gone.
            if !output.report.is_empty() {
                let _ = writeln!(io::stdout(), "{}", output.report);
            } else if output.code == 0 && is_watched() && !args.iter().any(|arg| arg == "--quiet") {
                let _ = writeln!(io::stderr(), "No issues found");
            }
            if !output.notes.is_empty() {
                let _ = writeln!(io::stderr(), "{}", output.notes);
            }
            ExitCode::from(output.code)
        }
        Err((message, code)) => {
            eprintln!("{message}");
            ExitCode::from(code)
        }
    }
}

/// The directory of the repository, in a workflow of GitHub.
fn repository_on_github() -> Option<String> {
    env::var("GITHUB_ACTIONS")
        .ok()
        .filter(|value| value == "true")?;
    env::var("GITHUB_WORKSPACE").ok()
}

/// Whether a person sees the output, there or in the log of CI.
fn is_watched() -> bool {
    io::stderr().is_terminal() || env::var_os("CI").is_some_and(|value| !value.is_empty())
}
