pub mod app;
pub mod cli;
pub mod config;
pub mod filesystem;

use cli::command;

fn main() {
    command::run()
}
