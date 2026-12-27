use super::copy::CopyArgs;
use super::create::CreateArgs;
use super::delete::DeleteArgs;
use super::find::FindArgs;
use super::list::ListArgs;
use super::r#move::MoveArgs;
use super::restore::RestoreArgs;
use super::recover::RecoverArgs;
use super::write::WriteArgs;
use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(name = "bro", version, about = "A plain-language resource management CLI.")]
pub(crate) struct Cli {
    #[command(subcommand)] pub(crate) command: Commands,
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
    /// Restrict resource operations to a provider-defined resource kind.
    #[arg(long, value_name = "KIND", global = true)]
    kind: Option<String>,
}

#[derive(Debug, Subcommand)]
pub(crate) enum ConfigCommand { Set { key: String, value: String }, Get { key: String }, List, Unset { key: String } }
#[derive(Debug, Subcommand)]
pub(crate) enum EnvCommand { Set { name: String, value: String }, Get { name: String }, List, Unset { name: String } }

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
    /// Restore a resource from a bro delete recovery path.
    Restore(RestoreArgs),
    /// List or permanently purge quarantined resources.
    Recover(RecoverArgs),
    /// Find files, directories, or matching file content.
    Find(FindArgs),
    /// List files or directories as a tree.
    List(ListArgs),
    /// Write UTF-8 content to one or more files.
    Write(WriteArgs),
    #[command(subcommand)]
    Config(ConfigCommand),
    #[command(subcommand)]
    Env(EnvCommand),
    /// Generate shell completion scripts.
    Completions,
}

impl Commands {
    pub(crate) fn name(&self) -> &'static str {
        match self {
            Self::Create(_) => "create", Self::Delete(_) => "delete", Self::Copy(_) => "copy",
            Self::Move(_) => "move", Self::Restore(_) => "restore", Self::Recover(_) => "recover", Self::Find(_) => "find", Self::List(_) => "list", Self::Write(_) => "write", Self::Config(_) => "config", Self::Env(_) => "env", Self::Completions => "completions",
        }
    }

    pub(crate) fn known_output_types(&self) -> Option<Vec<String>> {
        let types = match self {
            Self::Create(args) => args.known_output_types(),
            Self::Delete(args) => args.known_output_types(),
            Self::Find(args) => args.known_output_types(),
            Self::List(args) => args.known_output_types(),
            Self::Write(args) => args.known_output_types(),
            Self::Copy(_) | Self::Move(_) | Self::Restore(_) | Self::Recover(_) | Self::Config(_) | Self::Env(_) | Self::Completions => None,
        };
        types.map(|values| values.into_iter().map(|kind| kind.label().to_owned()).collect())
    }
}


mod runner;
pub(crate) use runner::run_cli;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::context::AppContext;
    use crate::config::ConfigFile;
    use crate::output::report::CommandReport;
    use std::ffi::OsString;
    use crate::output::contract::{CommandOutput, ResourceDescriptor};
    use crate::output::filesystem::{ResourceRef, ResourceType};
    use serde_json::{Value, json};
    use crate::language::{MatchOperator, PipelineStage, SortDirection, SortField, WhereExpr, WherePredicate, parse_age, parse_size, split_pipeline};
    use crate::cli::execution::{execute_config_command, execute_env_command, resources_from_report, selection_report, execute_pipeline};

    #[test]
    fn where_filters_provider_defined_attributes_and_opaque_locations() -> anyhow::Result<()> {
        let resource = ResourceDescriptor::new("job-42", "background_job", Some("queue://critical/job-42"))?
            .with_provider("queue")
            .with_attribute("status", "running")
            .with_attribute("owner", "platform-team");
        let status = WhereExpr::parse(&["where", "attribute.status", "=", "running"].map(OsString::from))?;
        let owner = WhereExpr::parse(&["where", "attribute.owner", "starts-with", "platform"].map(OsString::from))?;
        let location = WhereExpr::parse(&["where", "location", "contains", "critical"].map(OsString::from))?;
        assert!(status.matches(&resource));
        assert!(owner.matches(&resource));
        assert!(location.matches(&resource));
        assert!(!WhereExpr::parse(&["where", "attribute.status", "=", "queued"].map(OsString::from))?.matches(&resource));
        Ok(())
    }

    #[test]
    fn restore_accepts_an_inferred_or_explicit_destination() {
        let inferred = Cli::try_parse_from(["bro", "restore", ".bro-trash-1-2-3-notes.txt"]).unwrap();
        assert!(matches!(inferred.command, Commands::Restore(_)));
        let explicit = Cli::try_parse_from(["bro", "restore", ".bro-trash-1-2-3-notes.txt", "restored.txt"]).unwrap();
        assert!(matches!(explicit.command, Commands::Restore(_)));
    }

    #[test]
    fn recovery_purge_requires_one_unambiguous_retention_scope() {
        assert!(Cli::try_parse_from(["bro", "recover", "purge", "--all", "--retention", "--yes"]).is_err());
        assert!(Cli::try_parse_from(["bro", "recover", "purge", "--older-than", "30d", "--retention", "--yes"]).is_err());
        assert!(Cli::try_parse_from(["bro", "recover", "purge", "--retention", "--yes"]).is_ok());
    }

    #[test]
    fn pipeline_consumes_typed_output_instead_of_json_shape() -> anyhow::Result<()> {
        let mut report = CommandReport::empty();
        report.data = Some(json!({"matches": [{"path": "wrong.json.path", "resource_type": "file"}]}));
        report.output = Some(crate::output::filesystem::output([
            ResourceRef::new("/typed/path", ResourceType::Directory),
        ]));
        let resources = resources_from_report(&report, "test")?;
        assert_eq!(resources.len(), 1);
        assert_eq!(resources[0].kind.as_str(), "directory");
        assert_eq!(resources[0].location.as_deref(), Some("/typed/path"));
        Ok(())
    }

    #[test]
    fn pipeline_accepts_provider_neutral_output_without_filesystem_paths() -> anyhow::Result<()> {
        let mut report = CommandReport::empty();
        report.output = Some(CommandOutput::new([
            ResourceDescriptor::new("users/42", "database_row", Some("db://users/42"))?
                .with_attribute("table", "users"),
        ]));
        let resources = resources_from_report(&report, "database")?;
        assert_eq!(resources.len(), 1);
        assert_eq!(resources[0].kind.as_str(), "database_row");
        assert_eq!(resources[0].location.as_deref(), Some("db://users/42"));
        assert!(!resources[0].attributes.contains_key("filesystem_path"));
        Ok(())
    }

    #[test]
    fn generic_resources_survive_pipeline_selection_reports() -> anyhow::Result<()> {
        let resource = ResourceDescriptor::new("users/42", "database_row", Some("db://users/42"))?
            .with_provider("postgres")
            .with_attribute("name", "Ada")
            .with_attribute("status", "active");
        let selected = selection_report("where", "selected database row".to_owned(), vec![resource.clone()]);
        let propagated = resources_from_report(&selected, "where")?;
        assert_eq!(propagated, vec![resource.clone()]);
        assert_eq!(propagated[0].provider.as_deref(), Some("postgres"));
        assert_eq!(propagated[0].attributes["status"], "active");
        Ok(())
    }

    #[test]
    fn pipeline_rejects_unknown_output_schema_versions() {
        let mut report = CommandReport::empty();
        report.output = Some(CommandOutput { schema_version: 999, items: Vec::new() });
        assert!(resources_from_report(&report, "future-command").is_err());
    }

    #[test] fn splits_pipeline_stages() {
        let args = ["bro", "find", "dir", "docs", ".", "and", "copy", "to", "backup/"].map(OsString::from);
        let segments = split_pipeline(&args).unwrap();
        assert_eq!(segments.len(), 2);
        assert_eq!(segments[1], ["copy", "to", "backup/"].map(OsString::from));
    }
    #[test] fn rejects_empty_pipeline_stage() {
        let args = ["bro", "find", "docs", "and", "and", "delete"].map(OsString::from);
        assert!(split_pipeline(&args).is_err());
    }
    #[test] fn parses_where_stage_and_narrows_known_resource_types() {
        let stage = PipelineStage::parse(&["where", "type", "=", "file"].map(OsString::from)).unwrap();
        assert!(matches!(stage, PipelineStage::Where(WhereExpr::Predicate(WherePredicate::Kind(ref kind))) if kind == "file"));
        assert_eq!(stage.known_output_types(Some(vec!["file".to_owned(), "directory".to_owned()])), Some(vec!["file".to_owned()]));
        assert_eq!(stage.known_output_types(Some(vec!["directory".to_owned()])), Some(Vec::new()));
        assert_eq!(stage.known_output_types(None), Some(vec!["file".to_owned()]));
    }

    #[test]
    fn where_language_accepts_provider_defined_resource_kinds() -> anyhow::Result<()> {
        let expression = WhereExpr::parse(&["where", "type", "=", "database_row"].map(OsString::from))?;
        let row = ResourceDescriptor::new("users/42", "database_row", Some("db://users/42"))?;
        let other = ResourceDescriptor::new("job-7", "background_job", None::<String>)?;
        assert!(expression.matches(&row));
        assert!(!expression.matches(&other));
        assert_eq!(expression.known_types(), Some(vec!["database_row".to_owned()]));
        Ok(())
    }

    #[test]
    fn where_type_inference_respects_and_or_precedence() -> anyhow::Result<()> {
        let and = WhereExpr::parse(&["where", "type", "=", "file", "and", "extension", "=", "rs"].map(OsString::from))?;
        assert_eq!(and.known_types(), Some(vec!["file".to_owned()]));
        let or = WhereExpr::parse(&["where", "type", "=", "file", "or", "type", "=", "dir"].map(OsString::from))?;
        assert_eq!(or.known_types(), Some(vec!["file".to_owned(), "directory".to_owned()]));
        let mixed = WhereExpr::parse(&["where", "type", "=", "file", "or", "extension", "=", "rs"].map(OsString::from))?;
        assert_eq!(mixed.known_types(), None);
        Ok(())
    }

    #[test]
    fn where_parentheses_override_sql_precedence_and_allow_nesting() -> anyhow::Result<()> {
        use tempfile::tempdir;
        let temp=tempdir()?;
        std::fs::write(temp.path().join("main.rs"),"fn main(){}")?;
        std::fs::write(temp.path().join("notes.md"),"notes")?;
        std::fs::create_dir(temp.path().join("README-folder"))?;
        let tokens=["where","(","type","=","file","or","name","contains","README",")","and","(","extension","=","rs","or","name","=","README-folder",")"].map(OsString::from);
        let expression=WhereExpr::parse(&tokens)?;
        let rust=ResourceRef::new(temp.path().join("main.rs"),ResourceType::File);
        let notes=ResourceRef::new(temp.path().join("notes.md"),ResourceType::File);
        let readme=ResourceRef::new(temp.path().join("README-folder"),ResourceType::Directory);
        assert!(expression.matches(&rust.descriptor()));
        assert!(!expression.matches(&notes.descriptor()));
        assert!(expression.matches(&readme.descriptor()));
        let nested=["where","(","type","=","file","or","(","name","contains","README",")",")","and","extension","=","rs"].map(OsString::from);
        assert!(WhereExpr::parse(&nested)?.matches(&rust.descriptor()));
        Ok(())
    }

    #[test]
    fn where_parentheses_report_unmatched_and_unexpected_tokens() {
        let missing=["where","(","type","=","file"].map(OsString::from);
        let extra=["where","type","=","file",")"].map(OsString::from);
        let empty=["where","(",")"].map(OsString::from);
        assert!(WhereExpr::parse(&missing).unwrap_err().to_string().contains("unclosed"));
        assert!(WhereExpr::parse(&extra).unwrap_err().to_string().contains("unexpected"));
        assert!(WhereExpr::parse(&empty).is_err());
    }

    #[test]
    fn parses_name_and_path_filter_operators() -> anyhow::Result<()> {
        let name = PipelineStage::parse(&["where", "name", "ends-with", ".rs"].map(OsString::from))?;
        let path = PipelineStage::parse(&["where", "path", "contains", "/src/"].map(OsString::from))?;
        assert!(matches!(name, PipelineStage::Where(WhereExpr::Predicate(WherePredicate::Name(MatchOperator::EndsWith, ref value))) if value == ".rs"));
        assert!(matches!(path, PipelineStage::Where(WhereExpr::Predicate(WherePredicate::Path(MatchOperator::Contains, ref value))) if value == "/src/"));
        assert!(PipelineStage::parse(&["where", "name", "regex", "x"].map(OsString::from)).is_err());
        assert!(PipelineStage::parse(&["where", "name", "contains", ""].map(OsString::from)).is_err());
        Ok(())
    }

    #[test]
    fn where_supports_and_or_with_sql_precedence_and_metadata() -> anyhow::Result<()> {
        use tempfile::tempdir;
        let temp = tempdir()?;
        std::fs::write(temp.path().join("main.rs"), "fn main() {}")?;
        std::fs::write(temp.path().join("notes.md"), "notes")?;
        std::fs::create_dir(temp.path().join("README-folder"))?;
        let tokens = ["where", "type", "=", "file", "and", "extension", "=", "rs", "or", "name", "contains", "README"]
            .map(OsString::from);
        let expression = WhereExpr::parse(&tokens)?;
        let main = ResourceRef::new(temp.path().join("main.rs"), ResourceType::File);
        let notes = ResourceRef::new(temp.path().join("notes.md"), ResourceType::File);
        let readme = ResourceRef::new(temp.path().join("README-folder"), ResourceType::Directory);
        assert!(expression.matches(&main.descriptor()));
        assert!(!expression.matches(&notes.descriptor()));
        assert!(expression.matches(&readme.descriptor()));
        let size = WhereExpr::parse(&["where", "size", ">=", "1B"].map(OsString::from))?;
        assert!(size.matches(&main.descriptor()));
        assert_eq!(parse_size("2KiB")?, 2048);
        assert_eq!(parse_size("2MB")?, 2_000_000);
        assert!(parse_size("-1").is_err());
        Ok(())
    }

    #[test]
    fn modified_predicate_uses_relative_age_windows_and_extension_excludes_directories() -> anyhow::Result<()> {
        use std::time::{Duration,SystemTime};
        use tempfile::tempdir;
        assert!(matches!(PipelineStage::parse(&["where","modified",">","7d"].map(OsString::from))?,PipelineStage::Where(_)));
        assert_eq!(parse_age("2w")?,Duration::from_secs(1_209_600));
        assert_eq!(parse_age("24h")?,Duration::from_secs(86_400));
        assert!(parse_age("-1d").is_err());
        assert!(parse_age("2months").is_err());
        let temp=tempdir()?;
        let recent=temp.path().join("recent.rs");
        let old=temp.path().join("old.rs");
        std::fs::write(&recent,"recent")?;
        std::fs::write(&old,"old")?;
        let old_time=SystemTime::now()-Duration::from_secs(10*86_400);
        std::fs::File::open(&old)?.set_times(std::fs::FileTimes::new().set_modified(old_time))?;
        let recent_ref=ResourceRef::new(&recent,ResourceType::File);
        let old_ref=ResourceRef::new(&old,ResourceType::File);
        let newer=WhereExpr::parse(&["where","modified",">","7d"].map(OsString::from))?;
        assert!(newer.matches(&recent_ref.descriptor()));
        assert!(!newer.matches(&old_ref.descriptor()));
        let older=WhereExpr::parse(&["where","modified","<","7d"].map(OsString::from))?;
        assert!(!older.matches(&recent_ref.descriptor()));
        assert!(older.matches(&old_ref.descriptor()));
        let extension=WhereExpr::parse(&["where","extension","=","rs"].map(OsString::from))?;
        let directory=ResourceRef::new(temp.path().join("folder.rs"),ResourceType::Directory);
        assert!(!extension.matches(&directory.descriptor()));
        Ok(())
    }

    #[test]
    fn standalone_where_starts_a_pipeline_and_boolean_and_is_not_a_stage_separator() -> anyhow::Result<()> {
        let args = ["bro", "list", ".", "where", "type", "=", "file", "and", "extension", "=", "rs", "or", "name", "contains", "README", "and", "copy", "to", "backup/"].map(OsString::from);
        let segments = split_pipeline(&args)?;
        assert_eq!(segments.len(), 3);
        assert_eq!(segments[2][0], OsString::from("copy"));
        let expression = PipelineStage::parse(&segments[1])?;
        assert!(matches!(expression, PipelineStage::Where(_)));
        assert!(matches!(WhereExpr::parse(&segments[1])?, WhereExpr::Or(_, _)));
        Ok(())
    }

    #[test]
    fn name_and_path_predicates_filter_typed_resources() {
        let resources = [
            ResourceRef::new("/workspace/src/main.rs", ResourceType::File),
            ResourceRef::new("/workspace/src/lib.rs", ResourceType::File),
            ResourceRef::new("/workspace/docs/readme.md", ResourceType::File),
            ResourceRef::new("/workspace/src", ResourceType::Directory),
        ];
        let by_name = WhereExpr::Predicate(WherePredicate::Name(MatchOperator::EndsWith, ".rs".to_string()));
        let selected = resources.iter().filter(|resource| by_name.matches(&resource.descriptor())).collect::<Vec<_>>();
        assert_eq!(selected.len(), 2);
        let by_path = WhereExpr::Predicate(WherePredicate::Path(MatchOperator::Contains, "/docs/".to_string()));
        let selected = resources.iter().filter(|resource| by_path.matches(&resource.descriptor())).collect::<Vec<_>>();
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].path, PathBuf::from("/workspace/docs/readme.md"));
    }

    #[test]
    fn config_and_env_commands_persist_typed_values() -> anyhow::Result<()> {
        use tempfile::tempdir;
        let temp = tempdir()?;
        let path = temp.path().join("bro/config.json");
        let mut config = ConfigFile::default();
        let set = execute_config_command(ConfigCommand::Set { key: "recursive".into(), value: "true".into() }, &mut config, &path);
        assert_eq!(set.exit_code, 0);
        let env = execute_env_command(EnvCommand::Set { name: "RETRY_LIMIT".into(), value: "5".into() }, &mut config, &path);
        assert_eq!(env.exit_code, 0);
        let loaded = ConfigFile::load(&path)?;
        assert!(loaded.bool_setting("recursive"));
        assert_eq!(loaded.get_env("RETRY_LIMIT"), Some(&Value::from(5)));
        assert_eq!(execute_env_command(EnvCommand::Get { name: "RETRY_LIMIT".into() }, &mut config, &path).exit_code, 0);
        assert_eq!(execute_config_command(ConfigCommand::Unset { key: "recursive".into() }, &mut config, &path).exit_code, 0);
        assert!(!ConfigFile::load(&path)?.bool_setting("recursive"));
        Ok(())
    }

    #[test]
    fn cli_parses_config_and_env_management_commands() {
        assert!(Cli::try_parse_from(["bro", "config", "set", "recursive", "true"]).is_ok());
        assert!(Cli::try_parse_from(["bro", "config", "get", "recursive"]).is_ok());
        assert!(Cli::try_parse_from(["bro", "env", "set", "PORT", "8080"]).is_ok());
        assert!(Cli::try_parse_from(["bro", "env", "list"]).is_ok());
    }

    #[test]
    fn parses_sequence_pipeline_stages_and_rejects_invalid_counts() -> anyhow::Result<()> {
        assert!(matches!(PipelineStage::parse(&["take", "3"].map(OsString::from))?, PipelineStage::Take(3)));
        assert!(matches!(PipelineStage::parse(&["skip", "0"].map(OsString::from))?, PipelineStage::Skip(0)));
        assert!(matches!(PipelineStage::parse(&["reverse"].map(OsString::from))?, PipelineStage::Reverse));
        assert!(PipelineStage::parse(&["take", "-1"].map(OsString::from)).is_err());
        assert!(PipelineStage::parse(&["skip", "many"].map(OsString::from)).is_err());
        Ok(())
    }

    #[test]
    fn parses_sort_fields_and_directions() -> anyhow::Result<()> {
        assert!(matches!(PipelineStage::parse(&["sort", "name"].map(OsString::from))?, PipelineStage::Sort(SortField::Name, SortDirection::Ascending)));
        assert!(matches!(PipelineStage::parse(&["sort", "path", "desc"].map(OsString::from))?, PipelineStage::Sort(SortField::Path, SortDirection::Descending)));
        assert!(PipelineStage::parse(&["sort", "size"].map(OsString::from)).is_err());
        assert!(PipelineStage::parse(&["sort", "name", "sideways"].map(OsString::from)).is_err());
        Ok(())
    }

    #[test]
    fn sequence_stages_select_and_reorder_resources_before_writing() -> anyhow::Result<()> {
        use crate::utils::ui::Ui;
        use tempfile::tempdir;
        let temp = tempdir()?;
        for name in ["alpha.txt", "beta.txt", "gamma.txt"] {
            std::fs::write(temp.path().join(name), "old")?;
        }
        let context = AppContext {
            cwd: temp.path().to_path_buf(), config_path: None, config: ConfigFile::default(), env: Default::default(), verbose: false, quiet: true,
            force: true, recursive: false, yes: false, json: false, dry_run: false,
            excludes: vec![], exclude_defaults: false, ui: Ui::new(true, false),
        };
        let first = Cli::try_parse_from(["bro", "list", "."])?.command;
        let stages = vec![
            PipelineStage::parse(&["where", "type", "=", "file"].map(OsString::from))?,
            PipelineStage::parse(&["skip", "1"].map(OsString::from))?,
            PipelineStage::parse(&["sort", "name", "desc"].map(OsString::from))?,
            PipelineStage::parse(&["take", "1"].map(OsString::from))?,
            PipelineStage::parse(&["reverse"].map(OsString::from))?,
            PipelineStage::parse(&["write", "file", "updated"].map(OsString::from))?,
        ];
        let report = execute_pipeline(&context, first, stages)?;
        assert_eq!(report.exit_code, 0);
        assert_eq!(std::fs::read_to_string(temp.path().join("alpha.txt"))?, "old");
        assert_eq!(std::fs::read_to_string(temp.path().join("beta.txt"))?, "old");
        assert_eq!(std::fs::read_to_string(temp.path().join("gamma.txt"))?, "updated");
        assert_eq!(report.output.as_ref().unwrap().items.len(), 1);
        Ok(())
    }

    #[test]
    fn reverse_stage_reorders_resources_consumed_by_copy() -> anyhow::Result<()> {
        use crate::utils::ui::Ui;
        use tempfile::tempdir;
        let temp = tempdir()?;
        for name in ["alpha.txt", "beta.txt", "gamma.txt"] {
            std::fs::write(temp.path().join(name), name)?;
        }
        let context = AppContext {
            cwd: temp.path().to_path_buf(), config_path: None, config: ConfigFile::default(), env: Default::default(), verbose: false, quiet: true,
            force: false, recursive: false, yes: false, json: false, dry_run: false,
            excludes: vec![], exclude_defaults: false, ui: Ui::new(true, false),
        };
        let first = Cli::try_parse_from(["bro", "list", "."])?.command;
        let stages = vec![
            PipelineStage::parse(&["where", "type", "=", "file"].map(OsString::from))?,
            PipelineStage::parse(&["skip", "1"].map(OsString::from))?,
            PipelineStage::parse(&["reverse"].map(OsString::from))?,
            PipelineStage::parse(&["copy", "to", "backup/"].map(OsString::from))?,
        ];
        let report = execute_pipeline(&context, first, stages)?;
        assert_eq!(report.exit_code, 0);
        let copied = &report.output.as_ref().unwrap().items;
        assert_eq!(copied.iter().map(|item| std::path::Path::new(item.location.as_deref().unwrap()).file_name().unwrap().to_string_lossy().to_string()).collect::<Vec<_>>(), ["gamma.txt", "beta.txt"]);
        assert_eq!(std::fs::read_to_string(temp.path().join("backup/gamma.txt"))?, "gamma.txt");
        assert_eq!(std::fs::read_to_string(temp.path().join("backup/beta.txt"))?, "beta.txt");
        Ok(())
    }

    #[test]
    fn reverse_stage_changes_resource_order_and_take_zero_selects_nothing() -> anyhow::Result<()> {
        let resources = [
            ResourceRef::new("/workspace/a", ResourceType::File),
            ResourceRef::new("/workspace/b", ResourceType::File),
            ResourceRef::new("/workspace/c", ResourceType::File),
        ];
        let mut reversed = resources.iter().map(ResourceRef::descriptor).collect::<Vec<_>>();
        reversed.reverse();
        let report = selection_report("reverse", "reversed resource order".to_string(), reversed);
        assert_eq!(report.output.unwrap().items, vec![
            ResourceRef::new("/workspace/c", ResourceType::File).descriptor(),
            ResourceRef::new("/workspace/b", ResourceType::File).descriptor(),
            ResourceRef::new("/workspace/a", ResourceType::File).descriptor(),
        ]);
        let empty = selection_report("take", "first 0 resources".to_string(), resources.iter().take(0).map(ResourceRef::descriptor).collect());
        assert!(empty.output.unwrap().items.is_empty());
        Ok(())
    }

    #[test]
    fn where_stage_filters_mixed_results_before_file_write() -> anyhow::Result<()> {
        use crate::utils::ui::Ui;
        use tempfile::tempdir;
        let temp = tempdir()?;
        std::fs::create_dir(temp.path().join("folder"))?;
        std::fs::write(temp.path().join("note.txt"), "old")?;
        let context = AppContext {
            cwd: temp.path().to_path_buf(), config_path: None, config: ConfigFile::default(), env: Default::default(), verbose: false, quiet: true,
            force: true, recursive: false, yes: false, json: false, dry_run: false,
            excludes: vec![], exclude_defaults: false, ui: Ui::new(true, false),
        };
        let first = Cli::try_parse_from(["bro", "list", "."])?.command;
        let stages = vec![
            PipelineStage::parse(&["where", "type", "=", "file"].map(OsString::from))?,
            PipelineStage::parse(&["where", "name", "ends-with", ".txt"].map(OsString::from))?,
            PipelineStage::parse(&["write", "file", "updated"].map(OsString::from))?,
        ];
        let report = execute_pipeline(&context, first, stages)?;
        assert_eq!(report.exit_code, 0);
        assert_eq!(std::fs::read_to_string(temp.path().join("note.txt"))?, "updated");
        assert!(temp.path().join("folder").is_dir());
        assert_eq!(report.output.as_ref().unwrap().items.len(), 1);
        assert_eq!(report.output.as_ref().unwrap().items[0].kind.as_str(), "file");
        Ok(())
    }

    #[test] fn parses_copy_stage_contract() {
        let args = ["copy", "to", "new-packages/"].map(OsString::from);
        assert!(matches!(PipelineStage::parse(&args).unwrap(), PipelineStage::CopyTo(_)));
    }
    #[test] fn rejects_create_path_traversal() {
        let args = ["create", "file", "../outside"].map(OsString::from);
        assert!(PipelineStage::parse(&args).is_err());
    }

    #[test]
    fn executes_find_create_write_pipeline() -> anyhow::Result<()> {
        use crate::utils::ui::Ui;
        use tempfile::tempdir;
        let temp = tempdir()?;
        std::fs::create_dir(temp.path().join("docs"))?;
        let context = AppContext {
            cwd: temp.path().to_path_buf(), config_path: None, config: ConfigFile::default(), env: Default::default(), verbose: false, quiet: true,
            force: true, recursive: false, yes: false, json: false, dry_run: false,
            excludes: vec![], exclude_defaults: false, ui: Ui::new(true, false),
        };
        let first = Cli::try_parse_from(["bro", "find", "dir", "docs/", "."])?.command;
        let stages = vec![
            PipelineStage::parse(&["create", "file", "README.md"].map(OsString::from))?,
            PipelineStage::parse(&["write", "file", "Hello"].map(OsString::from))?,
        ];
        let report = execute_pipeline(&context, first, stages)?;
        assert_eq!(report.exit_code, 0);
        assert_eq!(std::fs::read_to_string(temp.path().join("docs/README.md"))?, "Hello");
        Ok(())
    }

    #[test]
    fn pipeline_copy_consumes_find_directory_results() -> anyhow::Result<()> {
        use crate::utils::ui::Ui;
        use tempfile::tempdir;
        let temp = tempdir()?;
        std::fs::create_dir_all(temp.path().join("packages/nested"))?;
        std::fs::write(temp.path().join("packages/nested/file.txt"), "payload")?;
        let context = AppContext {
            cwd: temp.path().to_path_buf(), config_path: None, config: ConfigFile::default(), env: Default::default(), verbose: false, quiet: true,
            force: false, recursive: false, yes: false, json: false, dry_run: false,
            excludes: vec![], exclude_defaults: false, ui: Ui::new(true, false),
        };
        let first = Cli::try_parse_from(["bro", "find", "dir", "packages/", "."])?.command;
        let stages = vec![PipelineStage::parse(&["copy", "to", "backup/"].map(OsString::from))?];
        let report = execute_pipeline(&context, first, stages)?;
        assert_eq!(report.exit_code, 0);
        assert_eq!(std::fs::read_to_string(temp.path().join("backup/packages/nested/file.txt"))?, "payload");
        Ok(())
    }

    #[test]
    fn dry_run_pipeline_propagates_planned_resources_without_mutating() -> anyhow::Result<()> {
        use crate::utils::ui::Ui;
        use tempfile::tempdir;
        let temp = tempdir()?;
        std::fs::create_dir(temp.path().join("docs"))?;
        let context = AppContext {
            cwd: temp.path().to_path_buf(), config_path: None, config: ConfigFile::default(), env: Default::default(), verbose: false, quiet: true,
            force: true, recursive: false, yes: false, json: false, dry_run: true,
            excludes: vec![], exclude_defaults: false, ui: Ui::new(true, false),
        };
        let first = Cli::try_parse_from(["bro", "find", "dir", "docs/", "."])?.command;
        let stages = vec![
            PipelineStage::parse(&["create", "file", "README.md"].map(OsString::from))?,
            PipelineStage::parse(&["write", "file", "Hello"].map(OsString::from))?,
        ];
        let report = execute_pipeline(&context, first, stages)?;
        assert_eq!(report.exit_code, 0);
        assert!(!temp.path().join("docs/README.md").exists());
        let output = report.output.as_ref().unwrap();
        assert_eq!(output.items.len(), 1);
        assert_eq!(output.items[0].kind.as_str(), "file");
        let data = report.data.as_ref().unwrap();
        assert_eq!(data["stages"][1]["data"]["items"][0]["status"], "planned");
        assert_eq!(data["stages"][2]["data"]["items"][0]["status"], "planned");
        assert_eq!(data["stages"][2]["output"]["items"][0]["kind"], "file");
        Ok(())
    }

    #[test]
    fn statically_invalid_pipeline_is_rejected_before_initial_command_mutates() -> anyhow::Result<()> {
        use crate::utils::ui::Ui;
        use tempfile::tempdir;
        let temp = tempdir()?;
        let context = AppContext {
            cwd: temp.path().to_path_buf(), config_path: None, config: ConfigFile::default(), env: Default::default(), verbose: false, quiet: true,
            force: false, recursive: false, yes: false, json: false, dry_run: false,
            excludes: vec![], exclude_defaults: false, ui: Ui::new(true, false),
        };
        let first = Cli::try_parse_from(["bro", "create", "file", "first.txt"])?.command;
        let stages = vec![PipelineStage::parse(&["create", "file", "child.txt"].map(OsString::from))?];
        assert!(execute_pipeline(&context, first, stages).is_err());
        assert!(!temp.path().join("first.txt").exists());
        Ok(())
    }
    #[test]
    fn pipelines_can_copy_then_delete_using_the_same_typed_contract() -> anyhow::Result<()> {
        use crate::utils::ui::Ui;
        use tempfile::tempdir;
        let temp = tempdir()?;
        std::fs::create_dir(temp.path().join("docs"))?;
        std::fs::write(temp.path().join("docs/notes.txt"), "needle")?;
        let context = AppContext {
            cwd: temp.path().to_path_buf(), config_path: None, config: ConfigFile::default(), env: Default::default(), verbose: false, quiet: true,
            force: false, recursive: false, yes: false, json: false, dry_run: false,
            excludes: vec![], exclude_defaults: false, ui: Ui::new(true, false),
        };
        let first = Cli::try_parse_from(["bro", "find", "file", "needle", "."])?.command;
        let stages = vec![
            PipelineStage::parse(&["copy", "to", "backup/"].map(OsString::from))?,
            PipelineStage::parse(&["delete", "file"].map(OsString::from))?,
        ];
        let report = execute_pipeline(&context, first, stages)?;
        assert_eq!(report.exit_code, 0);
        assert!(temp.path().join("docs/notes.txt").is_file());
        assert!(!temp.path().join("backup/notes.txt").exists());
        assert!(report.output.as_ref().unwrap().items.is_empty());
        Ok(())
    }

    #[test]
    fn pipeline_stage_parser_accepts_resource_type_aliases() -> anyhow::Result<()> {
        let create = PipelineStage::parse(&["create", "dir", "child"].map(OsString::from))?;
        assert!(matches!(create, PipelineStage::Create(kind, _) if kind == "directory"));
        let delete = PipelineStage::parse(&["delete", "directory"].map(OsString::from))?;
        assert!(matches!(delete, PipelineStage::Delete(Some(kind)) if kind == "directory"));
        Ok(())
    }

    #[test]
    fn failed_pipeline_stage_prevents_later_mutations() -> anyhow::Result<()> {
        use crate::utils::ui::Ui;
        use tempfile::tempdir;
        let temp = tempdir()?;
        std::fs::create_dir(temp.path().join("docs"))?;
        std::fs::write(temp.path().join("docs/README.md"), "preserve")?;
        let context = AppContext {
            cwd: temp.path().to_path_buf(), config_path: None, config: ConfigFile::default(), env: Default::default(), verbose: false, quiet: true,
            force: false, recursive: false, yes: false, json: false, dry_run: false,
            excludes: vec![], exclude_defaults: false, ui: Ui::new(true, false),
        };
        let first = Cli::try_parse_from(["bro", "find", "dir", "docs", "."])?.command;
        let stages = vec![
            PipelineStage::parse(&["create", "file", "README.md"].map(OsString::from))?,
            PipelineStage::parse(&["write", "file", "overwrite"].map(OsString::from))?,
        ];
        let report = execute_pipeline(&context, first, stages)?;
        assert_eq!(report.exit_code, 1);
        assert_eq!(std::fs::read_to_string(temp.path().join("docs/README.md"))?, "preserve");
        Ok(())
    }

    #[test]
    fn provider_parameter_preflight_rejects_later_stage_before_initial_copy_mutates() -> anyhow::Result<()> {
        use crate::utils::ui::Ui;
        use tempfile::tempdir;

        let temp = tempdir()?;
        std::fs::write(temp.path().join("source.txt"), "source")?;
        let context = AppContext {
            cwd: temp.path().to_path_buf(),
            config_path: None,
            config: ConfigFile::default(),
            env: Default::default(),
            verbose: false,
            quiet: true,
            force: false,
            recursive: false,
            yes: false,
            json: false,
            dry_run: false,
            excludes: vec![],
            exclude_defaults: false,
            ui: Ui::new(true, false),
        };
        let first = Cli::try_parse_from(["bro", "copy", "source.txt", "copied.txt"])?.command;
        let stages = vec![
            PipelineStage::parse(&["create", "unsupported-kind", "child"].map(OsString::from))?,
        ];

        assert!(execute_pipeline(&context, first, stages).is_err());
        assert!(!temp.path().join("copied.txt").exists());
        Ok(())
    }

}



#[cfg(test)]
mod cli_parse_tests {
    use super::*;
    use crate::language::{hoist_global_options, split_pipeline, MatchOperator, WhereExpr, WherePredicate};
    use std::ffi::OsString;
    #[test] fn parses_shorthand_create() { assert!(Cli::try_parse_from(["bro", "create", "main.ts", "packages/"]).is_ok()); }
    #[test] fn parses_shorthand_copy() { assert!(Cli::try_parse_from(["bro", "copy", "src/", "resource/"]).is_ok()); }
    #[test] fn parses_multiple_copy_sources() { assert!(Cli::try_parse_from(["bro", "copy", "src/", "packages/", "-t", "project/"]).is_ok()); }
    #[test] fn parses_shorthand_delete() { assert!(Cli::try_parse_from(["bro", "delete", "old.txt"]).is_ok()); }
    #[test] fn parses_explicit_delete() { assert!(Cli::try_parse_from(["bro", "delete", "dir", "cache/"]).is_ok()); }
    #[test] fn parses_restore_source_and_destination() { assert!(Cli::try_parse_from(["bro", "restore", ".bro-trash-123-456", "restored.txt"]).is_ok()); }
    #[test] fn parses_shorthand_move() { assert!(Cli::try_parse_from(["bro", "move", "src/", "resource/"]).is_ok()); }
    #[test] fn parses_multiple_move_sources() { assert!(Cli::try_parse_from(["bro", "move", "a.txt", "b.txt", "-t", "backup/"]).is_ok()); }
    #[test] fn parses_shorthand_find() { assert!(Cli::try_parse_from(["bro", "find", "needle", "./src/"]).is_ok()); }
    #[test] fn parses_typed_file_find_with_auto() { assert!(Cli::try_parse_from(["bro", "find", "file", "needle", "./src/", "--auto"]).is_ok()); }
    #[test] fn parses_typed_directory_find() { assert!(Cli::try_parse_from(["bro", "find", "dir", "packages", "./"]).is_ok()); }
    #[test] fn parses_find_file_listing() { assert!(Cli::try_parse_from(["bro", "find", "file"]).is_ok()); }
    #[test] fn parses_find_directory_listing() { assert!(Cli::try_parse_from(["bro", "find", "dir"]).is_ok()); }
    #[test] fn parses_recursive_list_with_repeated_excludes() { assert!(Cli::try_parse_from(["bro", "list", "dir", ".", "-r", "-e", "node_modules", "-e", "docs", "--exclude-defaults"]).is_ok()); }
    #[test] fn parses_file_list_with_path() { assert!(Cli::try_parse_from(["bro", "list", "file", "./src"]).is_ok()); }
    #[test] fn parses_shorthand_list_path() { assert!(Cli::try_parse_from(["bro", "list", "."]).is_ok()); }
    #[test] fn parses_shorthand_recursive_list_path() { assert!(Cli::try_parse_from(["bro", "list", ".", "-r"]).is_ok()); }
    #[test] fn treats_terminal_and_as_a_write_value() { let args = ["bro", "find", "file", "needle", "and"].map(OsString::from); assert_eq!(split_pipeline(&args).unwrap().len(), 1); }
    #[test] fn parses_write_command() { assert!(Cli::try_parse_from(["bro", "write", "README.md", "--content", "Hello"]).is_ok()); }
    #[test] fn parses_pipeline_global_force_after_final_stage() {
        let segments = vec![["find", "dir", "docs"].into_iter().map(OsString::from).collect(), ["write", "file", "Hello", "--force"].into_iter().map(OsString::from).collect()];
        let (_, globals) = hoist_global_options(segments);
        assert_eq!(globals, vec![OsString::from("--force")]);
    }

    #[test]
    fn cli_where_adapter_uses_shared_language_grammar_and_semantics() -> anyhow::Result<()> {
        let equals = WhereExpr::parse(&[
            "where", "name", "equals", "main.rs",
        ].map(OsString::from))?;
        assert!(matches!(
            equals,
            WhereExpr::Predicate(WherePredicate::Name(MatchOperator::Equals, ref value))
                if value == "main.rs"
        ));

        let grouped = WhereExpr::parse(&[
            "where", "(", "type", "=", "file", "or", "type", "=", "dir", ")",
            "and", "extension", "=", "rs",
        ].map(OsString::from))?;
        assert!(matches!(&grouped, WhereExpr::And(left, _) if matches!(left.as_ref(), WhereExpr::Group(_))));
        assert_eq!(
            grouped.known_types(),
            Some(vec!["file".to_owned(), "directory".to_owned()])
        );
        Ok(())
    }
}