mod app;
mod cli;
use bro_config as config;
use bro_filesystem as filesystem;
mod language;
mod output;
mod utils;

fn main() -> std::process::ExitCode {
    cli::command::run_cli()
}
