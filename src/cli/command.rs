use super::copy::CopyArgs;
use super::create::CreateArgs;
use super::delete::DeleteArgs;
use super::find::FindArgs;
use super::list::ListArgs;
use super::r#move::MoveArgs;
use crate::app::{application::Application, context::AppContext};
use crate::output::{report::CommandReport, response::CommandResponse};
use crate::utils::{time::unix_timestamp_ms, ui::Ui};
use clap::{Parser, Subcommand};
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

#[derive(Debug, Parser)]
#[command(name = "bro", version, about = "A filesystem management CLI.")]
pub(crate) struct Cli {
    #[command(subcommand)] command: Commands,
    #[arg(short, long, global = true)] force: bool,
    #[arg(short, long, global = true)] recursive: bool,
    #[arg(short, long, global = true, conflicts_with = "quiet")] verbose: bool,
    #[arg(short, long, global = true, conflicts_with = "verbose")] quiet: bool,
    #[arg(short, long, global = true)] yes: bool,
    #[arg(long, global = true)] json: bool,
    #[arg(long, global = true)] dry_run: bool,
    #[arg(short = 'e', long = "exclude", value_name = "NAME", action = clap::ArgAction::Append, global = true)]
    excludes: Vec<String>,
    #[arg(long, global = true)] exclude_defaults: bool,
    #[arg(long, value_name = "DIR", global = true)] cwd: Option<PathBuf>,
    #[arg(long, value_name = "FILE", global = true)] config: Option<PathBuf>,
}

#[derive(Debug, Subcommand)]
pub(crate) enum Commands {
    /// Create files or directories.
    Create(CreateArgs),
    /// Delete files or directories.
    Delete(DeleteArgs),
    /// Copy files or directories.
    Copy(CopyArgs),
    /// Move files or directories.
    Move(MoveArgs),
    /// Find files, directories, or matching file content.
    Find(FindArgs),
    /// List files or directories as a tree.
    List(ListArgs),
}
impl Commands {
    fn name(&self) -> &'static str {
        match self { Self::Create(_) => "create", Self::Delete(_) => "delete", Self::Copy(_) => "copy", Self::Move(_) => "move", Self::Find(_) => "find", Self::List(_) => "list" }
    }
}

pub(crate) fn run_cli() -> ExitCode {
    let cli = Cli::parse();
    let command_name = cli.command.name();
    let started_at = unix_timestamp_ms();
    let timer = Instant::now();
    let current_dir = std::env::current_dir();
    let process_cwd = current_dir.as_ref().map(Clone::clone).unwrap_or_else(|_| PathBuf::from("."));
    let cwd = cli.cwd.map_or_else(|| process_cwd.clone(), |path| if path.is_absolute() { path } else { process_cwd.join(path) });
    let config_path = cli.config.map(|path| if path.is_absolute() { path } else { cwd.join(path) });
    let ui = Ui::new(cli.quiet || cli.json, cli.verbose);
    let context = AppContext { cwd: cwd.clone(), config_path, verbose: cli.verbose, quiet: cli.quiet, force: cli.force, recursive: cli.recursive, yes: cli.yes, json: cli.json, dry_run: cli.dry_run, excludes: cli.excludes, exclude_defaults: cli.exclude_defaults, ui: ui.clone() };
    let report = match current_dir {
        Ok(_) => Application::new(context).execute(cli.command).unwrap_or_else(|error| CommandReport::failure(format!("{error:#}"))),
        Err(error) => CommandReport::failure(format!("Could not determine the current working directory: {error}")),
    };
    let duration_ms = timer.elapsed().as_millis().min(u64::MAX as u128) as u64;
    let response = CommandResponse::from_report(command_name, cwd.display().to_string(), started_at, duration_ms, &report);
    if cli.json {
        if let Err(error) = write_json(&response) { eprintln!("[error] Could not write JSON response: {error}"); return ExitCode::FAILURE; }
    } else { report.render_human(&ui); }
    ExitCode::from(report.exit_code.clamp(0, 255) as u8)
}
fn write_json(response: &CommandResponse) -> io::Result<()> {
    let stdout = io::stdout(); let mut output = stdout.lock();
    serde_json::to_writer_pretty(&mut output, response).map_err(io::Error::other)?;
    output.write_all(b"\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn parses_shorthand_create() { assert!(Cli::try_parse_from(["bro", "create", "main.ts", "packages/"]).is_ok()); }
    #[test] fn parses_shorthand_copy() { assert!(Cli::try_parse_from(["bro", "copy", "src/", "resource/"]).is_ok()); }
    #[test] fn parses_multiple_copy_sources() { assert!(Cli::try_parse_from(["bro", "copy", "src/", "packages/", "-t", "project/"]).is_ok()); }
    #[test] fn parses_shorthand_delete() { assert!(Cli::try_parse_from(["bro", "delete", "old.txt"]).is_ok()); }
    #[test] fn parses_explicit_delete() { assert!(Cli::try_parse_from(["bro", "delete", "dir", "cache/"]).is_ok()); }
    #[test] fn parses_shorthand_move() { assert!(Cli::try_parse_from(["bro", "move", "src/", "resource/"]).is_ok()); }
    #[test] fn parses_multiple_move_sources() { assert!(Cli::try_parse_from(["bro", "move", "a.txt", "b.txt", "-t", "backup/"]).is_ok()); }
    #[test] fn parses_shorthand_find() { assert!(Cli::try_parse_from(["bro", "find", "needle", "./src/"]).is_ok()); }
    #[test] fn parses_typed_file_find_with_auto() { assert!(Cli::try_parse_from(["bro", "find", "file", "needle", "./src/", "--auto"]).is_ok()); }
    #[test] fn parses_typed_directory_find() { assert!(Cli::try_parse_from(["bro", "find", "dir", "packages", "./"]).is_ok()); }
    #[test] fn parses_find_file_listing() { assert!(Cli::try_parse_from(["bro", "find", "file"]).is_ok()); }
    #[test] fn parses_find_directory_listing() { assert!(Cli::try_parse_from(["bro", "find", "dir"]).is_ok()); }
    #[test] fn parses_recursive_list_with_repeated_excludes() {
        assert!(Cli::try_parse_from(["bro", "list", "dir", ".", "-r", "-e", "node_modules", "-e", "docs", "--exclude-defaults"]).is_ok());
    }
    #[test] fn parses_file_list_with_path() { assert!(Cli::try_parse_from(["bro", "list", "file", "./src"]).is_ok()); }
    #[test] fn parses_shorthand_list_path() { assert!(Cli::try_parse_from(["bro", "list", "."]).is_ok()); }
    #[test] fn parses_shorthand_recursive_list_path() { assert!(Cli::try_parse_from(["bro", "list", ".", "-r"]).is_ok()); }
}
