use super::{Cli, Commands};
use super::super::completion;
use crate::language::{PipelineStage, hoist_global_options, split_pipeline};
use crate::cli::execution::{execute_config_command, execute_env_command, execute_pipeline};
use clap::Parser;
use std::ffi::OsString;
use std::path::PathBuf;
use crate::app::{application::Application, context::AppContext};
use crate::config::{ConfigFile, default_config_path};
use crate::output::{report::CommandReport, response::CommandResponse};
use crate::utils::{diagnostics::format_error, time::unix_timestamp_ms, ui::Ui};
use std::io::{self, Write};
use std::process::ExitCode;
use std::time::Instant;

pub(crate) fn run_cli() -> ExitCode {
    let raw = std::env::args_os().collect::<Vec<_>>();
    if completion::handle_internal(&raw) { return ExitCode::SUCCESS; }
    let segments = match split_pipeline(&raw) {
        Ok(segments) => segments,
        Err(error) => { eprintln!("[error] {}", format_error(&error)); return ExitCode::FAILURE; }
    };
    let is_pipeline = segments.len() > 1;
    let (segments, global_args) = hoist_global_options(segments);
    let mut first = vec![OsString::from("bro")];
    first.extend(global_args);
    first.extend(segments.first().cloned().unwrap_or_default());
    let cli = Cli::parse_from(first);

    let command_name = if is_pipeline { "pipeline" } else { cli.command.name() };
    let started_at = unix_timestamp_ms();
    let timer = Instant::now();
    let current_dir = std::env::current_dir();
    let process_cwd = current_dir.as_ref().map(Clone::clone).unwrap_or_else(|_| PathBuf::from("."));
    let cwd = cli.cwd.as_ref().map_or_else(|| process_cwd.clone(), |path| if path.is_absolute() { path.clone() } else { process_cwd.join(path) });
    let selected_config_path = cli.config.as_ref().cloned().unwrap_or_else(default_config_path);
    let config_path = if selected_config_path.is_absolute() { selected_config_path } else { cwd.join(selected_config_path) };
    let mut ui = Ui::new(cli.quiet || cli.json, cli.verbose);
    let report = match current_dir {
        Err(error) => CommandReport::failure(format!("Could not determine the current working directory: {error}")),
        Ok(_) => match ConfigFile::load(&config_path) {
            Err(error) => CommandReport::failure(format_error(&error)),
            Ok(mut configuration) => match cli.command {
                Commands::Config(action) => execute_config_command(action, &mut configuration, &config_path),
                Commands::Env(action) => execute_env_command(action, &mut configuration, &config_path),
                command => {
                    let verbose = cli.verbose || (!cli.quiet && configuration.bool_setting("verbose") && !configuration.bool_setting("quiet"));
                    let quiet = cli.quiet || (!cli.verbose && configuration.bool_setting("quiet"));
                    let mut excludes = configuration.string_array_setting("excludes");
                    excludes.extend(cli.excludes.clone());
                    ui = Ui::new(quiet || cli.json, verbose);
                    let context = AppContext {
                        cwd: cwd.clone(), config_path: Some(config_path.clone()), config: configuration.clone(), env: configuration.env.clone(),
                        verbose, quiet, force: cli.force || configuration.bool_setting("force"),
                        recursive: cli.recursive || configuration.bool_setting("recursive"),
                        yes: cli.yes || configuration.bool_setting("yes"), json: cli.json, dry_run: cli.dry_run,
                        excludes, exclude_defaults: cli.exclude_defaults || configuration.bool_setting("exclude_defaults"), ui: ui.clone(),
                    };
                    if is_pipeline {
                        let stages = segments.iter().skip(1).map(|tokens| PipelineStage::parse(tokens)).collect::<anyhow::Result<Vec<_>>>();
                        match stages {
                            Ok(stages) => execute_pipeline(&context, command, stages).unwrap_or_else(|error| CommandReport::failure(format_error(&error))),
                            Err(error) => CommandReport::failure(format_error(&error)),
                        }
                    } else {
                        Application::new(context).execute(command).unwrap_or_else(|error| CommandReport::failure(format_error(&error)))
                    }
                }
            },
        },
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
