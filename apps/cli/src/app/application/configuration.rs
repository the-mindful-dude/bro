//! Configuration and environment command application services.
//!
//! These operations persist the host configuration independently of pipeline
//! execution and are exposed to the language invocation adapter registry.

use crate::config::{ConfigFile, parse_typed_value};
use crate::output::report::CommandReport;
use crate::utils::diagnostics::format_error;
use anyhow::Context;
use serde_json::{Value, json};
use std::path::Path;

/// Execute a configuration action from validated language argument roles.
pub(crate) fn execute_config_invocation(
    action: &str,
    key: Option<&str>,
    raw_value: Option<&str>,
    config: &mut ConfigFile,
    path: &Path,
) -> CommandReport {
    let Some(key) = key else {
        if action == "list" {
            let mut report = CommandReport::empty();
            report.info(serde_json::to_string_pretty(&config.settings).unwrap_or_else(|_| "{}".into()));
            report.data = Some(Value::Object(config.settings.clone()));
            return report;
        }
        return CommandReport::failure("configuration action requires a key");
    };
    match action {
        "set" => {
            let Some(raw_value) = raw_value else { return CommandReport::failure("config set requires a value"); };
            let value = parse_typed_value(raw_value);
            if let Err(error) = config.set_setting(key, value.clone()).and_then(|_| config.save(path)) {
                return CommandReport::failure(format_error(&error));
            }
            let mut report = CommandReport::empty();
            report.success(format!("Set config '{key}'"));
            report.data = Some(json!({"key": key, "value": value}));
            report
        }
        "get" => match config.get_setting(key) {
            Some(value) => {
                let mut report = CommandReport::empty();
                report.info(format!("{key} = {value}"));
                report.data = Some(json!({"key": key, "value": value}));
                report
            }
            None => CommandReport::failure(crate::utils::diagnostics::format_message(&format!("config key '{key}' is not set"))),
        },
        "unset" => {
            if !config.unset_setting(key) { return CommandReport::failure(format!("config key '{key}' is not set")); }
            if let Err(error) = config.save(path) { return CommandReport::failure(format!("{error:#}")); }
            let mut report = CommandReport::empty();
            report.success(format!("Removed config '{key}'"));
            report.data = Some(json!({"key": key, "removed": true}));
            report
        }
        other => CommandReport::failure(format!("unsupported config action '{other}'")),
    }
}

/// Execute a Bro environment action from validated language argument roles.
pub(crate) fn execute_env_invocation(
    action: &str,
    name: Option<&str>,
    raw_value: Option<&str>,
    config: &mut ConfigFile,
    path: &Path,
) -> CommandReport {
    let Some(name) = name else {
        if action == "list" {
            let mut report = CommandReport::empty();
            report.info(serde_json::to_string_pretty(&config.env).unwrap_or_else(|_| "{}".into()));
            report.data = Some(Value::Object(config.env.clone()));
            return report;
        }
        return CommandReport::failure("environment action requires a name");
    };
    match action {
        "set" => {
            let Some(raw_value) = raw_value else { return CommandReport::failure("env set requires a value"); };
            let value = parse_typed_value(raw_value);
            if let Err(error) = config.set_env(name, value.clone()).and_then(|_| config.save(path)) {
                return CommandReport::failure(format!("{error:#}"));
            }
            let mut report = CommandReport::empty();
            report.success(format!("Set bro env '{name}'"));
            report.data = Some(json!({"name": name, "value": value}));
            report
        }
        "get" => match config.get_env(name) {
            Some(value) => {
                let mut report = CommandReport::empty();
                report.info(format!("{name} = {value}"));
                report.data = Some(json!({"name": name, "value": value}));
                report
            }
            None => CommandReport::failure(crate::utils::diagnostics::format_message(&format!("bro env '{name}' is not set"))),
        },
        "unset" => {
            if !config.unset_env(name) { return CommandReport::failure(format!("bro env '{name}' is not set")); }
            if let Err(error) = config.save(path) { return CommandReport::failure(format!("{error:#}")); }
            let mut report = CommandReport::empty();
            report.success(format!("Removed bro env '{name}'"));
            report.data = Some(json!({"name": name, "removed": true}));
            report
        }
        other => CommandReport::failure(format!("unsupported env action '{other}'")),
    }
}


