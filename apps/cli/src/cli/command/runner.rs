use super::Cli;
use super::super::completion;
use crate::language::{PipelineStage, hoist_global_options, split_pipeline};
use platform::language::{BuiltinLanguageFrontend, CommandInvocation, LanguageRegistry, parse_command_tokens};
use clap::Parser;
use std::ffi::OsString;
use std::path::PathBuf;
use crate::app::{application::Application, context::AppContext};
use crate::config::{ConfigFile, default_config_path};
use crate::output::{report::CommandReport, response::CommandResponse};
use crate::utils::{diagnostics::format_error, time::unix_timestamp_ms, ui::Ui};
use std::io::{self, Write};
use std::sync::Arc;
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
    // The global Clap field only decodes the option; semantic validation and
    // execution consume the corresponding language invocation option.
    let _decoded_kind = cli.kind.as_deref();
    // Clap remains the terminal argument decoder. Bro's language catalog is
    // the semantic authority for command names, option contracts, and arity.
    // Keep this validation on the original command segment so path-bearing
    // OsStrings remain untouched for the actual CLI execution path.
    // Validate the first command identically for standalone commands and
    // pipelines. Pipeline stages are parsed separately, but the producer must
    // still enter the application through its canonical validated invocation.
    let (primary_invocation, schema_validation_error) =
        match segments.first().map(|tokens| validate_primary_command(tokens)) {
            Some(Ok(invocation)) => (Some(invocation), None),
            Some(Err(error)) => (None, Some(format_error(&error))),
            None => (None, None),
        };

    let command_name = if is_pipeline {
        "pipeline"
    } else {
        primary_invocation.as_ref()
            .map(|invocation| invocation.canonical_command.as_str())
            .unwrap_or_else(|| cli.command.name())
    };
    let started_at = unix_timestamp_ms();
    let timer = Instant::now();
    let current_dir = std::env::current_dir();
    let process_cwd = current_dir.as_ref().map(Clone::clone).unwrap_or_else(|_| PathBuf::from("."));
    let cwd = cli.cwd.as_ref().map_or_else(|| process_cwd.clone(), |path| if path.is_absolute() { path.clone() } else { process_cwd.join(path) });
    let selected_config_path = cli.config.as_ref().cloned().unwrap_or_else(default_config_path);
    let config_path = if selected_config_path.is_absolute() { selected_config_path } else { cwd.join(selected_config_path) };
    let mut ui = Ui::new(cli.quiet || cli.json, cli.verbose);
    let report = if let Some(error) = schema_validation_error {
        CommandReport::failure(error)
    } else {
        match current_dir {
        Err(error) => CommandReport::failure(format!("Could not determine the current working directory: {error}")),
        Ok(_) => match ConfigFile::load(&config_path) {
            Err(error) => CommandReport::failure(format_error(&error)),
            Ok(configuration) => {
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
                        Ok(stages) => match Application::from_config(context) {
                            Ok(application) => application.execute_pipeline(cli.command, primary_invocation.as_ref().expect("pipeline producer must pass language validation"), stages)
                                .unwrap_or_else(|error| CommandReport::failure(format_error(&error))),
                            Err(error) => CommandReport::failure(format_error(&error)),
                        },
                        Err(error) => CommandReport::failure(format_error(&error)),
                    }
                } else {
                    match Application::from_config(context) {
                        Ok(application) => match primary_invocation.as_ref() {
                            Some(invocation) => application.execute_invocation(invocation),
                            None => Ok(CommandReport::failure("command did not produce a validated language invocation")),
                        }.unwrap_or_else(|error| CommandReport::failure(format_error(&error))),
                        Err(error) => CommandReport::failure(format_error(&error)),
                    }
                }
            },
        },
        }
    };
    let duration_ms = timer.elapsed().as_millis().min(u64::MAX as u128) as u64;
    let response = CommandResponse::from_report(command_name, cwd.display().to_string(), started_at, duration_ms, &report);
    if cli.json {
        if let Err(error) = write_json(&response) { eprintln!("[error] Could not write JSON response: {error}"); return ExitCode::FAILURE; }
    } else { report.render_human(&ui); }
    ExitCode::from(report.exit_code.clamp(0, 255) as u8)
}

fn validate_primary_command(tokens: &[OsString]) -> anyhow::Result<CommandInvocation> {
    let values = tokens.iter().map(|token| token.to_string_lossy().into_owned()).collect::<Vec<_>>();
    let mut registry = LanguageRegistry::new();
    registry.register(Arc::new(BuiltinLanguageFrontend::bro()))
        .map_err(|error| anyhow::Error::msg(error.to_string()))?;
    let profile = registry.resolve(["bro.native"])
        .map_err(|error| anyhow::Error::msg(error.to_string()))?;
    let catalog = profile.command_catalog()
        .map_err(|error| anyhow::Error::msg(error.to_string()))?;
    parse_command_tokens(&values, &catalog).map_err(|diagnostics| {
        anyhow::Error::msg(diagnostics.into_iter()
            .map(|diagnostic| format!("{}: {}", diagnostic.code, diagnostic.message))
            .collect::<Vec<_>>().join("; "))
    })
}

fn write_json(response: &CommandResponse) -> io::Result<()> {
    let stdout = io::stdout(); let mut output = stdout.lock();
    serde_json::to_writer_pretty(&mut output, response).map_err(io::Error::other)?;
    output.write_all(b"\n")
}


#[cfg(test)]
mod language_schema_tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    #[test]
    fn primary_cli_commands_are_checked_against_language_schemas() {
        assert!(validate_primary_command(&args(&["copy", "source", "destination"])).is_ok());
        assert!(validate_primary_command(&args(&["copy", "source", "-t", "destination"])).is_ok());
        assert!(validate_primary_command(&args(&["write", "file.txt", "--content", "hello"])).is_ok());
        assert!(validate_primary_command(&args(&["find", "file", "needle", "."])).is_ok());
        assert!(validate_primary_command(&args(&["list", "dir", "."])).is_ok());
    }

    #[test]
    fn cli_accepts_provider_defined_kind_filters() {
        for command_args in [
            &["create", "jobs", "--kind", "queue_record"][..],
            &["copy", "jobs/1", "backup/1", "--kind", "queue_record"][..],
            &["move", "jobs/1", "backup/1", "--kind", "queue_record"][..],
            &["delete", "jobs/1", "--kind", "queue_record"][..],
            &["find", "running", ".", "--kind", "queue_record"][..],
            &["list", ".", "--kind", "queue_record"][..],
        ] {
            assert!(validate_primary_command(&args(command_args)).is_ok(), "{command_args:?}");
            let mut argv = vec!["bro".to_owned()];
            argv.extend(command_args.iter().map(|value| (*value).to_owned()));
            assert!(Cli::try_parse_from(argv).is_ok(), "{command_args:?}");
        }
    }

    #[test]
    fn cli_uses_profile_resolved_canonical_command_identity() {
        let invocation = validate_primary_command(&args(&["copy", "source", "-t", "target"])).unwrap();
        assert_eq!(invocation.command, "copy");
        assert_eq!(invocation.canonical_command, "copy");
        assert_eq!(invocation.arguments[0].name, "source");
        assert_eq!(invocation.options[0].name, "to");
    }

    #[test]
    fn primary_cli_schema_rejects_unknown_options_and_missing_values() {
        let unknown = validate_primary_command(&args(&["find", "needle", "--not-a-real-option"]));
        assert!(unknown.unwrap_err().to_string().contains("SEM_UNKNOWN_COMMAND_OPTION"));
        let missing = validate_primary_command(&args(&["write", "file.txt"]));
        assert!(missing.unwrap_err().to_string().contains("SEM_REQUIRED_OPTION"));
        let missing_value = validate_primary_command(&args(&["copy", "source", "--to"]));
        assert!(missing_value.unwrap_err().to_string().contains("SEM_OPTION_VALUE_REQUIRED"));
    }
}
