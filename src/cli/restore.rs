use crate::{
    app::context::AppContext,
    filesystem::delete::{original_path, restore_quarantined},
    output::{
        contract::CommandOutput,
        filesystem::{ResourceRef, ResourceType},
        report::CommandReport,
    },
    utils::diagnostics::format_error,
};
use anyhow::Context;
use clap::Args;
use serde::Serialize;
use std::{fs, path::PathBuf};

#[derive(Debug, Args)]
pub(crate) struct RestoreArgs {
    #[arg(value_name = "RECOVERY_PATH")]
    recovery_path: PathBuf,
    #[arg(value_name = "DESTINATION")]
    destination: Option<PathBuf>,
}

#[derive(Debug, Serialize)]
struct RestoreData {
    recovery_path: String,
    destination: String,
    resource_type: ResourceType,
    status: &'static str,
}

pub(crate) struct RestoreManager;

impl RestoreManager {
    pub(crate) fn execute(
        &self,
        context: &AppContext,
        args: RestoreArgs,
    ) -> anyhow::Result<CommandReport> {
        let recovery = context.resolve_path(args.recovery_path);
        let inferred_destination = original_path(&recovery);
        let destination = match args.destination {
            Some(path) => context.resolve_path(path),
            None => inferred_destination.clone().ok_or_else(|| anyhow::anyhow!(
                "this recovery entry uses a legacy name without its original basename; provide DESTINATION explicitly"
            ))?,
        };
        let recovery_name = recovery.file_name().and_then(|value| value.to_str()).unwrap_or_default();
        if !recovery_name.starts_with(".bro-trash-") {
            anyhow::bail!("restore source is not a bro recovery path: {}", recovery.display());
        }
        let metadata = fs::symlink_metadata(&recovery)
            .with_context(|| format!("could not inspect recovery path '{}'", recovery.display()))?;
        let resource_type = if metadata.file_type().is_dir() {
            ResourceType::Directory
        } else {
            ResourceType::File
        };
        let destination_parent = destination
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."));
        let parent_metadata = fs::metadata(destination_parent).with_context(|| {
            format!("restore destination parent does not exist: '{}'", destination_parent.display())
        })?;
        if !parent_metadata.is_dir() {
            anyhow::bail!("restore destination parent is not a directory: {}", destination_parent.display());
        }
        match fs::symlink_metadata(&destination) {
            Ok(_) => anyhow::bail!(
                "restore destination already exists: {}; choose a different destination or move the existing resource first",
                destination.display()
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }

        let status = if context.dry_run {
            "planned"
        } else {
            restore_quarantined(&recovery, &destination)
                .with_context(|| format!(
                    "could not restore '{}' to '{}'",
                    recovery.display(),
                    destination.display()
                ))
                .map_err(|error| anyhow::anyhow!(format_error(&error)))?;
            "restored"
        };

        let mut report = CommandReport::empty();
        report.success(if context.dry_run {
            format!("Would restore {} to: {}", resource_type.label(), destination.display())
        } else {
            format!("Restored {} to: {}", resource_type.label(), destination.display())
        });
        report.output = Some(CommandOutput::filesystem([
            ResourceRef::new(destination.clone(), resource_type),
        ]));
        report.data = Some(serde_json::to_value(RestoreData {
            recovery_path: recovery.display().to_string(),
            destination: destination.display().to_string(),
            resource_type,
            status,
        })?);
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::ConfigFile, utils::ui::Ui};
    use tempfile::tempdir;

    fn context(cwd: PathBuf) -> AppContext {
        AppContext {
            cwd,
            config_path: None,
            config: ConfigFile::default(),
            env: Default::default(),
            verbose: false,
            quiet: true,
            force: false,
            recursive: false,
            yes: true,
            json: false,
            dry_run: false,
            excludes: vec![],
            exclude_defaults: false,
            ui: Ui::new(true, false),
        }
    }

    #[test]
    fn restores_a_quarantined_file_and_publishes_typed_output() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let original = temp.path().join("notes.txt");
        fs::write(&original, "recover this")?;
        let recovery = crate::filesystem::delete::quarantine(&original)?;
        let report = RestoreManager.execute(
            &context(temp.path().to_path_buf()),
            RestoreArgs {
                recovery_path: recovery.file_name().unwrap().into(),
                destination: Some(PathBuf::from("notes.txt")),
            },
        )?;
        assert_eq!(fs::read_to_string(original)?, "recover this");
        assert_eq!(report.data.as_ref().unwrap()["status"], "restored");
        assert_eq!(report.output.as_ref().unwrap().resources.len(), 1);
        assert_eq!(report.output.as_ref().unwrap().resources[0].resource_type, ResourceType::File);
        Ok(())
    }

    #[test]
    fn restores_directory_tree_and_rejects_existing_destination() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let original = temp.path().join("cache");
        fs::create_dir_all(original.join("nested"))?;
        fs::write(original.join("nested/state"), "state")?;
        let recovery = crate::filesystem::delete::quarantine(&original)?;
        let ctx = context(temp.path().to_path_buf());
        fs::write(&original, "occupied")?;
        let failed = RestoreManager.execute(
            &ctx,
            RestoreArgs {
                recovery_path: recovery.file_name().unwrap().into(),
                destination: Some(PathBuf::from("cache")),
            },
        );
        assert!(failed.is_err());
        fs::remove_file(&original)?;
        RestoreManager.execute(
            &ctx,
            RestoreArgs {
                recovery_path: recovery.file_name().unwrap().into(),
                destination: Some(PathBuf::from("cache")),
            },
        )?;
        assert_eq!(fs::read_to_string(original.join("nested/state"))?, "state");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn restores_symbolic_link_without_following_its_target() -> anyhow::Result<()> {
        use std::os::unix::fs::symlink;
        let temp = tempdir()?;
        let target = temp.path().join("target.txt");
        let original_link = temp.path().join("link.txt");
        fs::write(&target, "target data")?;
        symlink(&target, &original_link)?;
        let recovery = crate::filesystem::delete::quarantine(&original_link)?;
        RestoreManager.execute(
            &context(temp.path().to_path_buf()),
            RestoreArgs {
                recovery_path: recovery.file_name().unwrap().into(),
                destination: Some(PathBuf::from("link.txt")),
            },
        )?;
        assert!(fs::symlink_metadata(&original_link)?.file_type().is_symlink());
        assert_eq!(fs::read_to_string(target)?, "target data");
        Ok(())
    }

    #[test]
    fn infers_original_sibling_destination_when_omitted() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let original = temp.path().join("report-final.txt");
        fs::write(&original, "recover without typing destination")?;
        let recovery = crate::filesystem::delete::quarantine(&original)?;
        let report = RestoreManager.execute(
            &context(temp.path().to_path_buf()),
            RestoreArgs { recovery_path: recovery.file_name().unwrap().into(), destination: None },
        )?;
        assert_eq!(fs::read_to_string(&original)?, "recover without typing destination");
        assert_eq!(report.data.as_ref().unwrap()["destination"], original.display().to_string());
        Ok(())
    }

    #[test]
    fn legacy_recovery_requires_explicit_destination() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let legacy = temp.path().join(".bro-trash-12-123456789-0");
        fs::write(&legacy, "legacy")?;
        let result = RestoreManager.execute(
            &context(temp.path().to_path_buf()),
            RestoreArgs { recovery_path: legacy.file_name().unwrap().into(), destination: None },
        );
        assert!(result.unwrap_err().to_string().contains("legacy name"));
        assert!(legacy.exists());
        Ok(())
    }

    #[test]
    fn dry_run_does_not_move_recovery_resource() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let original = temp.path().join("item.txt");
        fs::write(&original, "contents")?;
        let recovery = crate::filesystem::delete::quarantine(&original)?;
        let mut ctx = context(temp.path().to_path_buf());
        ctx.dry_run = true;
        let report = RestoreManager.execute(
            &ctx,
            RestoreArgs {
                recovery_path: recovery.file_name().unwrap().into(),
                destination: Some(PathBuf::from("item.txt")),
            },
        )?;
        assert!(recovery.exists());
        assert!(!original.exists());
        assert_eq!(report.data.as_ref().unwrap()["status"], "planned");
        Ok(())
    }
}
