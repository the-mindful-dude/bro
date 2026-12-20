pub mod app;
pub mod cli;
pub mod config;
pub mod filesystem;

use app::context::{AppContext};
use cli::command;
use std::os;

fn main() {
    let app = AppContext{
        cwd: ".".into(),
        verbose: false,
        force: false,
        json: false
    };

    command::run_cli(&app);
}
