use std::process::ExitCode;

fn main() -> ExitCode {
    auden_store::set_channel(auden_store::Channel::Cli);
    auden_cli::run(std::env::args_os())
}
