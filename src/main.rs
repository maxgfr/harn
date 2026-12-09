use lexopt::prelude::*;
use std::process::ExitCode;

fn run() -> Result<(), lexopt::Error> {
    let mut parser = lexopt::Parser::from_env();

    match parser.next()? {
        Some(Long("version") | Short('V')) => println!("harn {}", harn::VERSION),
        Some(Long("help") | Short('h')) | None => {
            println!(
                "Usage: harn [OPTIONS]\n\nOptions:\n  -h, --help     Print help\n  -V, --version  Print version"
            );
        }
        Some(arg) => return Err(arg.unexpected()),
    }

    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("harn: {err}");
            ExitCode::FAILURE
        }
    }
}
