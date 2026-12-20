mod app;
mod cli;
mod config;
mod filesystem;

fn main() -> anyhow::Result<()> {
    cli::command::run_cli()
}
