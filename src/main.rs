use std::{
    env,
    io::{self, Write},
    process::ExitCode,
};

/// depcheck exits with -1.
const FAILURE: u8 = 255;

fn main() -> ExitCode {
    // The parser is recursive, so give deeply nested code more room than the
    // 2 MiB default. Only the part that gets used takes up memory.
    let pool = rayon::ThreadPoolBuilder::new()
        .stack_size(256 * 1024 * 1024)
        .build();
    let args: Vec<String> = env::args().skip(1).collect();
    let result = pool.map_err(|error| error.to_string()).and_then(|pool| {
        pool.install(|| match args.split_first() {
            Some((mode, args)) if mode == "--knip" => depclean::project::run(args),
            _ => {
                let (output, has_issue) = depclean::run(&args)?;
                Ok((output, if has_issue { FAILURE } else { 0 }))
            }
        })
    });
    match result {
        Ok((output, code)) => {
            // Nothing is left to do if the reader is gone.
            if !output.is_empty() {
                let _ = writeln!(io::stdout(), "{output}");
            }
            ExitCode::from(code)
        }
        Err(message) => {
            eprintln!("{message}");
            ExitCode::from(FAILURE)
        }
    }
}
