mod app;
mod cli;
mod config;
mod filesystem;
mod utils;

fn main() -> anyhow::Result<()> {
    cli::command::run_cli()
}
