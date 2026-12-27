mod app;
mod cli;
use config as config;
use filesystem as filesystem;
mod language;
mod output;
mod utils;

fn main() -> std::process::ExitCode {
    cli::command::run_cli()
}
