mod app;
mod cli;
mod filesystem;
mod output;
mod utils;

fn main() -> std::process::ExitCode {
    cli::command::run_cli()
}
