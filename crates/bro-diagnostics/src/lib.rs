use std::io;

/// Add a concrete recovery action to common filesystem and command errors.
pub fn format_error(error: &anyhow::Error) -> String {
    let message = format!("{error:#}");
    let kind = error
        .chain()
        .find_map(|cause| cause.downcast_ref::<io::Error>().map(io::Error::kind));
    format_message_with_kind(&message, kind)
}

/// Enrich errors already converted into command report messages.
pub fn format_message(message: &str) -> String {
    format_message_with_kind(message, None)
}

fn format_message_with_kind(message: &str, kind: Option<io::ErrorKind>) -> String {
    let lower = message.to_ascii_lowercase();
    let help = match kind {
        Some(io::ErrorKind::NotFound) => Some(
            "Check that the source and parent directory exist. Relative paths are resolved from bro's current working directory; use --cwd to change it. Run 'bro list <PARENT>' to inspect the directory, or create the missing resource with 'bro create file <PATH>' / 'bro create dir <PATH>'."
        ),
        Some(io::ErrorKind::PermissionDenied) => Some(
            "Check read/write/execute permissions on the source and every parent directory. Choose a destination you can write to; avoid elevated privileges unless the operation is trusted and requires them."
        ),
        Some(io::ErrorKind::AlreadyExists) => Some(
            "Choose a different destination, or use --force when replacing an existing resource of a compatible type is intended."
        ),
        Some(io::ErrorKind::NotADirectory) => Some(
            "A path component is a file where a directory is required. Inspect the parent with 'bro list <PARENT>' and correct the destination path."
        ),
        Some(io::ErrorKind::IsADirectory) => Some(
            "The path refers to a directory, but this operation expects a file. Use the matching 'dir' command or choose a file path."
        ),
        _ if lower.contains("permission denied") => Some(
            "Check read/write/execute permissions on the source and every parent directory. Choose a destination you can write to; avoid elevated privileges unless the operation is trusted and requires them."
        ),
        _ if lower.contains("no such file") || lower.contains("cannot find the path") => Some(
            "Check the path spelling and its parent directory. Relative paths use bro's working directory; use --cwd to change it. Run 'bro list <PARENT>' to inspect the location, or create the missing resource with 'bro create file <PATH>' / 'bro create dir <PATH>'."
        ),
        _ if lower.contains("not a directory") => Some(
            "A path component is a file where a directory is required. Inspect the parent with 'bro list <PARENT>' and correct the destination path."
        ),
        _ if lower.contains("is a directory") => Some(
            "This operation expects a file but found a directory. Use the matching 'dir' command or select a file path."
        ),
        _ if lower.contains("already exists") && !lower.contains("restore destination") => Some(
            "Choose a different destination, or use --force only when replacing the existing compatible resource is intended."
        ),
        _ if (lower.contains("cross-device") || lower.contains("cross filesystem") || lower.contains("cross-filesystem") || lower.contains("exdev")) && !lower.contains("could not restore") => Some(
            "The source and destination are on different filesystems. Use 'bro copy SOURCE DESTINATION' first, verify the copy, then remove the original with 'bro delete SOURCE'. For a non-empty directory, add --recursive. This keeps the original intact if copying fails."
        ),
        _ if lower.contains("could not install staged copy") && lower.contains("could not restore") => Some(
            "The staged copy could not be installed and the previous destination could not be restored automatically. Do not delete the .bro-copy-backup-* path named in the error. Inspect both paths and restore the backup manually when safe."
        ),
        _ if lower.contains("copy succeeded") && lower.contains("backup") => Some(
            "The new copy is already in place. Verify it, then inspect the hidden .bro-copy-backup-* path named in the error and remove that backup when its contents are no longer needed."
        ),
        _ if lower.contains("could not copy") => Some(
            "The staged copy could not be completed, so the existing destination was not committed over. Check that the source is readable, the destination filesystem has enough free space, and no process is changing the same paths; then retry."
        ),
        _ if lower.contains("could not install staged copy") => Some(
            "The staged copy was not installed. The original destination should remain in place; inspect the staging path if the error names one, resolve the filesystem issue, and retry the copy."
        ),
        _ if lower.contains("recovery paths cannot be deleted normally") => Some(
            "Use 'bro restore RECOVERY_PATH DESTINATION' to recover the resource. If you intentionally want to destroy the recovery copy, pass --permanent explicitly."
        ),
        _ if lower.contains("restore source is not a bro recovery path") => Some(
            "Use the exact recovery_path reported by a normal 'bro delete' operation. Permanently deleted resources cannot be restored."
        ),
        _ if lower.contains("restore destination already exists") => Some(
            "Restore never overwrites. Choose another destination, or move the existing resource out of the way before retrying."
        ),
        _ if lower.contains("could not restore") && lower.contains("cross-device") => Some(
            "Restore uses a same-filesystem rename. Restore to the original parent directory, where bro created the recovery path, then move the resource elsewhere if needed."
        ),
        _ if lower.contains("delete batch contains overlapping paths") => Some(
            "A directory and one of its descendants are both selected. Keep only the parent directory when using --recursive, or select individual children without also selecting their ancestor."
        ),
        _ if lower.contains("same resource more than once") => Some(
            "Remove duplicate paths from the command. Each resource can appear only once in a delete batch."
        ),
        _ if lower.contains("current working directory or one of its parents") || lower.contains("filesystem root") => Some(
            "bro protects the current working directory, its parent directories, and filesystem roots. Change to a narrower directory with --cwd and select a child resource instead."
        ),
        _ if lower.contains("directory is not empty") => Some(
            "Add --recursive only when you intend to move the entire directory tree. Normal deletion keeps the tree recoverable at a .bro-trash-* path; use --permanent only when irreversible removal is intended."
        ),
        _ if lower.contains("could not move") && lower.contains("recovery path") => Some(
            "The resource was not moved to recovery storage. Check that its parent directory is writable and that no other process is renaming or removing the path, then retry."
        ),
        _ if lower.contains("could not restore the previous destination") => Some(
            "The move and automatic rollback both failed. Do not delete the hidden .bro-backup-* path named in the error; inspect it and the destination, then restore the backup manually when safe."
        ),
        _ if lower.contains("move succeeded") && lower.contains("backup") => Some(
            "The new destination is already in place. Verify it, then inspect the hidden .bro-backup-* path named in the error and remove that backup when its contents are no longer needed."
        ),
        _ if lower.contains("destination already exists") => Some(
            "Choose another destination, or add --force to replace the existing compatible resource. Use 'bro --dry-run ...' first if you want to review the planned changes."
        ),
        _ if lower.contains("batch sources") && lower.contains("same destination") => Some(
            "Two or more sources have the same basename and would overwrite the same target. Rename one source, or move/copy them in separate commands with distinct destination paths."
        ),
        _ if lower.contains("destination") && lower.contains("also a source in this batch") => Some(
            "A batch move cannot safely swap or overwrite another source in the same batch. Move the resources through a separate temporary directory, or run the moves as separate commands after verifying each destination."
        ),
        _ if lower.contains("multiple sources") && (lower.contains("directory") || lower.contains("--to")) => Some(
            "Provide a directory destination with --to/-t, for example: 'bro copy a.txt b.txt --to backup/' or 'bro move a.txt b.txt -t archive/'."
        ),
        _ if lower.contains("at least one source") || lower.contains("provide at least one source") => Some(
            "Add a source path. For example: 'bro copy src/ backup/' or 'bro move a.txt archive/a.txt'."
        ),
        _ if lower.contains("symbolic link") || lower.contains("symlink") => Some(
            "bro does not follow symbolic links as ordinary destinations. Use the real target path explicitly, or choose a new non-symlink destination."
        ),
        _ if lower.contains("into itself") || lower.contains("descendant") => Some(
            "Choose a destination outside the source directory. For example, copy 'src/' to 'backup/src/' rather than to 'src/backup/'."
        ),
        _ if lower.contains("config key") && lower.contains("not set") => Some(
            "Inspect available settings with 'bro config list', or create the key with 'bro config set KEY VALUE'."
        ),
        _ if lower.contains("bro env") && lower.contains("not set") => Some(
            "Inspect stored values with 'bro env list', or create the value with 'bro env set NAME VALUE'. Names use letters, digits, and underscores, and must not start with a digit."
        ),
        _ if lower.contains("invalid") && lower.contains("environment") && lower.contains("name") => Some(
            "Use an environment name beginning with an ASCII letter or underscore, followed only by ASCII letters, digits, or underscores. Example: 'bro env set API_TOKEN VALUE'."
        ),
        _ if lower.contains("where clause") || lower.contains("where predicate") || lower.contains("unsupported where") => Some(
            "Check the predicate grammar. Examples: 'where type = file', 'where name contains README', and 'where size >= 10KB'. Quote '(' and ')' as separate shell arguments when grouping expressions."
        ),
        _ if lower.contains("pipeline stage") || lower.contains("invalid pipeline") => Some(
            "Pipeline stages follow the initial command with 'and'. See 'bro' command help or 'docs/commands/pipeline.md' for supported stages and their argument order."
        ),
        _ if lower.contains("expected a file source") || lower.contains("expected a directory source") => Some(
            "The explicit 'file' or 'dir' form restricts the source type. Use shorthand ('bro copy SOURCE DESTINATION') to infer the type, or select a source of the required type."
        ),
        _ if lower.contains("source and destination resolve to the same") => Some(
            "Choose a different destination path. --force cannot make a self-copy or self-move safe."
        ),
        _ => None,
    };

    match help {
        Some(help) if !message.contains("\nhelp:") => format!("{message}\nhelp: {help}"),
        _ => message.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_path_errors_explain_how_to_check_or_create_the_path() {
        let error = anyhow::Error::from(io::Error::new(io::ErrorKind::NotFound, "No such file or directory"));
        let rendered = format_error(&error);
        assert!(rendered.contains("help:"));
        assert!(rendered.contains("bro list <PARENT>"));
        assert!(rendered.contains("--cwd"));
    }

    #[test]
    fn permission_errors_recommend_a_writable_destination() {
        let error = anyhow::Error::from(io::Error::new(io::ErrorKind::PermissionDenied, "permission denied"));
        assert!(format_error(&error).contains("destination you can write to"));
    }

    #[test]
    fn conflict_and_cross_filesystem_errors_offer_safe_recovery() {
        assert!(format_message("destination already exists").contains("--force"));
        let cross_device = format_message("cross-filesystem moves are not supported");
        assert!(cross_device.contains("bro copy"));
        assert!(cross_device.contains("verify the copy"));
        assert!(cross_device.contains("bro delete"));
    }

    #[test]
    fn grammar_and_configuration_errors_include_relevant_examples() {
        assert!(format_message("unsupported where predicate").contains("where type = file"));
        assert!(format_message("invalid pipeline stage").contains("docs/commands/pipeline.md"));
        assert!(format_message("config key 'recursive' is not set").contains("bro config set"));
        assert!(format_message("bro env 'API_TOKEN' is not set").contains("bro env set"));
    }

    #[test]
    fn text_only_traversal_errors_receive_recovery_guidance() {
        assert!(format_message("Could not read directory: Permission denied").contains("permissions"));
        assert!(format_message("Could not inspect path: No such file or directory").contains("bro list <PARENT>"));
    }

    #[test]
    fn staged_copy_failures_explain_what_was_preserved_and_what_to_inspect() {
        let staging = format_message("could not copy directory from source to destination");
        assert!(staging.contains("existing destination was not committed over"));
        assert!(staging.contains("free space"));
        assert!(format_message("could not copy file from source to destination").contains("existing destination was not committed over"));

        let rollback = format_message("could not install staged copy at destination; could not restore previous destination");
        assert!(rollback.contains(".bro-copy-backup-*"));
        assert!(rollback.contains("restore the backup manually"));

        let cleanup = format_message("copy succeeded but backup could not be removed");
        assert!(cleanup.contains("new copy is already in place"));
        assert!(cleanup.contains(".bro-copy-backup-*"));
    }

    #[test]
    fn delete_preflight_errors_explain_safe_recovery_actions() {
        assert!(format_message("delete batch contains overlapping paths").contains("Keep only the parent directory"));
        assert!(format_message("the delete batch contains the same resource more than once").contains("Remove duplicate paths"));
        assert!(format_message("refusing to delete the current working directory or one of its parents").contains("Change to a narrower directory"));
        assert!(format_message("directory is not empty").contains("--recursive"));
    }

    #[test]
    fn restore_errors_explain_marker_and_no_overwrite_rules() {
        assert!(format_message("restore source is not a bro recovery path").contains("exact recovery_path"));
        assert!(format_message("restore destination already exists").contains("never overwrites"));
    }

    #[test]
    fn already_actionable_messages_are_not_decorated_twice() {
        let message = "failure
help: already fixed";
        assert_eq!(format_message(message), message);
    }
}
