use std::process::ExitCode;

fn main() -> ExitCode {
    auden_cli::run(std::env::args_os())
}
