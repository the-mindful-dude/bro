mod app;
mod cli;
mod config;
mod filesystem;
mod language;
mod output;
mod utils;

fn main() -> std::process::ExitCode {
    cli::command::run_cli()
}
