use super::completion;
use super::copy::{CopyArgs, CopyManager};
use super::create::{CreateArgs, CreateManager};
use super::delete::{DeleteArgs, DeleteManager};
use super::find::FindArgs;
use super::list::ListArgs;
use super::r#move::{MoveArgs, MoveManager};
use super::restore::RestoreArgs;
use super::recover::RecoverArgs;
use super::write::{WriteArgs, WriteManager};
use crate::app::{application::Application, context::AppContext};
use crate::config::{ConfigFile, default_config_path, parse_typed_value};
use crate::output::{contract::{ResourceRef, ResourceType}, report::{CommandReport, MessageLevel}, response::CommandResponse};
use crate::utils::{diagnostics::format_error, time::unix_timestamp_ms, ui::Ui};
use anyhow::{Context, bail};
use clap::{Parser, Subcommand};
use serde_json::{Value, json};
use std::ffi::OsString;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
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
    fn name(&self) -> &'static str {
        match self {
            Self::Create(_) => "create", Self::Delete(_) => "delete", Self::Copy(_) => "copy",
            Self::Move(_) => "move", Self::Restore(_) => "restore", Self::Recover(_) => "recover", Self::Find(_) => "find", Self::List(_) => "list", Self::Write(_) => "write", Self::Config(_) => "config", Self::Env(_) => "env", Self::Completions => "completions",
        }
    }

    fn known_output_types(&self) -> Option<Vec<ResourceType>> {
        match self {
            Self::Create(args) => args.known_output_types(),
            Self::Delete(args) => args.known_output_types(),
            Self::Find(args) => args.known_output_types(),
            Self::List(args) => args.known_output_types(),
            Self::Write(args) => args.known_output_types(),
            Self::Copy(_) | Self::Move(_) | Self::Restore(_) | Self::Recover(_) | Self::Config(_) | Self::Env(_) | Self::Completions => None,
        }
    }
}


#[derive(Debug, Clone, Copy)]
enum MatchOperator {
    Contains,
    Equals,
    StartsWith,
    EndsWith,
}

impl MatchOperator {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "contains" => Some(Self::Contains),
            "equals" => Some(Self::Equals),
            "starts-with" => Some(Self::StartsWith),
            "ends-with" => Some(Self::EndsWith),
            _ => None,
        }
    }

    fn matches(self, value: &str, expected: &str) -> bool {
        match self {
            Self::Contains => value.contains(expected),
            Self::Equals => value == expected,
            Self::StartsWith => value.starts_with(expected),
            Self::EndsWith => value.ends_with(expected),
        }
    }
}


#[derive(Debug, Clone, Copy)]
enum SortField {
    Name,
    Path,
}

impl SortField {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "name" => Some(Self::Name),
            "path" => Some(Self::Path),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Path => "path",
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum SortDirection {
    Ascending,
    Descending,
}

impl SortDirection {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "asc" => Some(Self::Ascending),
            "desc" => Some(Self::Descending),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Ascending => "ascending",
            Self::Descending => "descending",
        }
    }
}


#[derive(Debug, Clone, Copy)]
enum CompareOperator { Equal, Greater, GreaterEqual, Less, LessEqual }
impl CompareOperator {
 fn parse(v:&str)->Option<Self>{match v{"="|"=="=>Some(Self::Equal),">"=>Some(Self::Greater),">="=>Some(Self::GreaterEqual),"<"=>Some(Self::Less),"<="=>Some(Self::LessEqual),_=>None}}
 fn matches(self,a:u64,b:u64)->bool{match self{Self::Equal=>a==b,Self::Greater=>a>b,Self::GreaterEqual=>a>=b,Self::Less=>a<b,Self::LessEqual=>a<=b}}
}
#[derive(Debug)]
enum WherePredicate { Type(ResourceType), Name(MatchOperator,String), Path(MatchOperator,String), Extension(String), Size(CompareOperator,u64), Modified(CompareOperator,std::time::Duration) }
impl WherePredicate {
 fn matches(&self,r:&ResourceRef)->bool{match self{
  Self::Type(k)=>r.resource_type==*k,
  Self::Name(op,v)=>r.path.file_name().is_some_and(|n|op.matches(n.to_string_lossy().as_ref(),v)),
  Self::Path(op,v)=>op.matches(r.path.to_string_lossy().as_ref(),v),
  Self::Extension(v)=>r.resource_type==ResourceType::File && r.path.extension().is_some_and(|e|e.to_string_lossy()==v.trim_start_matches('.')),
  Self::Size(op,v)=>std::fs::metadata(&r.path).ok().filter(|m|m.is_file()).is_some_and(|m|op.matches(m.len(),*v)),
  Self::Modified(op,age)=>std::fs::metadata(&r.path).and_then(|m|m.modified()).ok().is_some_and(|modified| {
   let cutoff=std::time::SystemTime::now().checked_sub(*age).unwrap_or(std::time::UNIX_EPOCH);
   match op { CompareOperator::Equal=>modified.duration_since(cutoff).map(|d|d.as_secs()<=1).unwrap_or(false), CompareOperator::Greater=>modified>cutoff, CompareOperator::GreaterEqual=>modified>=cutoff, CompareOperator::Less=>modified<cutoff, CompareOperator::LessEqual=>modified<=cutoff }
  }),
 }}
}
#[derive(Debug)]
enum WhereExpr { Predicate(WherePredicate), And(Box<WhereExpr>,Box<WhereExpr>), Or(Box<WhereExpr>,Box<WhereExpr>) }
impl WhereExpr {
 fn matches(&self,r:&ResourceRef)->bool{match self{Self::Predicate(p)=>p.matches(r),Self::And(a,b)=>a.matches(r)&&b.matches(r),Self::Or(a,b)=>a.matches(r)||b.matches(r)}}
 fn known_types(&self)->Option<Vec<ResourceType>> {
  match self {
   Self::Predicate(WherePredicate::Type(kind))=>Some(vec![*kind]),
   Self::Predicate(_)=>None,
   Self::And(left,right)=>match(left.known_types(),right.known_types()){
    (Some(a),Some(b))=>Some(a.into_iter().filter(|kind|b.contains(kind)).collect()),
    (Some(a),None)|(None,Some(a))=>Some(a),
    (None,None)=>None,
   },
   Self::Or(left,right)=>match(left.known_types(),right.known_types()){
    (Some(a),Some(b))=>{let mut values=a;for kind in b{if !values.contains(&kind){values.push(kind)}}Some(values)},
    _=>None,
   },
  }
 }
 fn parse(t:&[OsString])->anyhow::Result<Self>{
  if t.first().and_then(|x|x.to_str())!=Some("where"){bail!("expected where clause")}
  let mut parser=WhereParser{tokens:t,index:1};
  let expression=parser.parse_or()?;
  if parser.index!=t.len(){
   let token=parser.tokens[parser.index].to_string_lossy();
   bail!("unexpected token '{token}' in where clause; check parentheses and boolean connectors")
  }
  Ok(expression)
 }
}
struct WhereParser<'a>{tokens:&'a [OsString],index:usize}
impl WhereParser<'_>{
 fn peek(&self)->Option<&str>{self.tokens.get(self.index).and_then(|v|v.to_str())}
 fn parse_or(&mut self)->anyhow::Result<WhereExpr>{
  let mut expression=self.parse_and()?;
  while self.peek()==Some("or"){
   self.index+=1;
   let right=self.parse_and()?;
   expression=WhereExpr::Or(Box::new(expression),Box::new(right));
  }
  Ok(expression)
 }
 fn parse_and(&mut self)->anyhow::Result<WhereExpr>{
  let mut expression=self.parse_primary()?;
  while self.peek()==Some("and"){
   self.index+=1;
   let right=self.parse_primary()?;
   expression=WhereExpr::And(Box::new(expression),Box::new(right));
  }
  Ok(expression)
 }
 fn parse_primary(&mut self)->anyhow::Result<WhereExpr>{
  if self.peek()==Some("("){
   self.index+=1;
   let expression=self.parse_or()?;
   if self.peek()!=Some(")"){bail!("unclosed '(' in where clause; add a matching ')'")}
   self.index+=1;
   return Ok(expression)
  }
  if self.peek()==Some(")"){bail!("unexpected ')' in where clause")}
  let field=self.peek().context("where clause is missing a field")?.to_owned();
  let operator=self.tokens.get(self.index+1).and_then(|v|v.to_str()).context("where predicate is missing an operator")?.to_owned();
  let value=self.tokens.get(self.index+2).and_then(|v|v.to_str()).context("where predicate is missing a value")?.to_owned();
  if value.is_empty()||value=="("||value==")"{bail!("where predicate value cannot be empty or a parenthesis")}
  self.index+=3;
  let predicate=match field.as_str(){
   "type" if matches!(operator.as_str(),"="|"==")=>WherePredicate::Type(ResourceType::parse(&value).context("type must be file or dir")?),
   "name"|"path"=>{let op=if matches!(operator.as_str(),"="|"=="){MatchOperator::Equals}else{MatchOperator::parse(&operator).context("name/path operators: =, contains, starts-with, ends-with")?};if field=="name"{WherePredicate::Name(op,value)}else{WherePredicate::Path(op,value)}},
   "extension" if matches!(operator.as_str(),"="|"==")=>WherePredicate::Extension(value.trim_start_matches('.').into()),
   "size"=>WherePredicate::Size(CompareOperator::parse(&operator).context("size operators: =, >, >=, <, <=")?,parse_size(&value)?),
   "modified"=>WherePredicate::Modified(CompareOperator::parse(&operator).context("modified operators: =, >, >=, <, <=")?,parse_age(&value)?),
   _=>bail!("unsupported where predicate '{field} {operator}'. Fields: type, name, path, extension, size, modified"),
  };
  Ok(WhereExpr::Predicate(predicate))
 }
}
fn parse_age(raw:&str)->anyhow::Result<std::time::Duration>{
 let value=raw.trim();
 let split=value.find(|ch:char|!ch.is_ascii_digit()).unwrap_or(value.len());
 let amount=value[..split].parse::<u64>().context("age must start with a non-negative integer")?;
 let multiplier=match value[split..].to_ascii_lowercase().as_str(){
  "s"|"sec"|"secs"=>1,
  "m"|"min"|"mins"=>60,
  "h"|"hr"|"hrs"=>3_600,
  "d"|"day"|"days"=>86_400,
  "w"|"week"|"weeks"=>604_800,
  _=>bail!("unknown age unit; use s, m, h, d, or w"),
 };
 Ok(std::time::Duration::from_secs(amount.checked_mul(multiplier).context("age value is too large")?))
}

fn parse_size(raw:&str)->anyhow::Result<u64>{
 let v=raw.trim();let i=v.find(|c:char|!c.is_ascii_digit()).unwrap_or(v.len());
 let n=v[..i].parse::<u64>().context("size must start with a non-negative integer")?;
 let u=v[i..].trim().to_ascii_lowercase();
 let m=match u.as_str(){""|"b"=>1,"k"|"kb"=>1_000,"m"|"mb"=>1_000_000,"g"|"gb"=>1_000_000_000,"kib"=>1_024,"mib"=>1_048_576,"gib"=>1_073_741_824,_=>bail!("unknown size unit '{u}'")};
 n.checked_mul(m).context("size value is too large")
}

#[derive(Debug)]
enum PipelineStage {
    CopyTo(PathBuf),
    MoveTo(PathBuf),
    Delete(Option<ResourceType>),
    Create(ResourceType, PathBuf),
    Write(String),
    Where(WhereExpr),
    Take(usize),
    Skip(usize),
    Reverse,
    Sort(SortField, SortDirection),
}

impl PipelineStage {
    fn parse(tokens: &[OsString]) -> anyhow::Result<Self> {
        let command = tokens.first().and_then(|token| token.to_str()).unwrap_or_default();
        match (command, tokens.len()) {
            ("copy", 3) if tokens[1] == "to" => Ok(Self::CopyTo(PathBuf::from(tokens[2].clone()))),
            ("move", 3) if tokens[1] == "to" => Ok(Self::MoveTo(PathBuf::from(tokens[2].clone()))),
            ("delete", 1) => Ok(Self::Delete(None)),
            ("delete", 2) => {
                let kind = tokens[1].to_str().and_then(ResourceType::parse);
                match kind {
                    Some(kind) => Ok(Self::Delete(Some(kind))),
                    None => bail!("delete pipeline stage accepts only 'file' or 'dir'"),
                }
            }
            ("create", 3) => {
                let kind = tokens[1].to_str().and_then(ResourceType::parse)
                    .context("create pipeline stage expects 'file' or 'dir'")?;
                let name = PathBuf::from(tokens[2].clone());
                if name.is_absolute() || name.components().count() != 1 || !matches!(name.components().next(), Some(Component::Normal(_))) {
                    bail!("pipeline create expects a single child name, not a path: {}", name.display());
                }
                Ok(Self::Create(kind, name))
            }
            ("write", 3) if tokens[1] == "file" => {
                let content = tokens[2].to_str().context("write pipeline content must be valid UTF-8")?;
                Ok(Self::Write(content.to_string()))
            }
            ("take", 2) => {
                let count = tokens[1].to_str().context("take count must be a non-negative integer")?
                    .parse::<usize>().context("take count must be a non-negative integer")?;
                Ok(Self::Take(count))
            }
            ("skip", 2) => {
                let count = tokens[1].to_str().context("skip count must be a non-negative integer")?
                    .parse::<usize>().context("skip count must be a non-negative integer")?;
                Ok(Self::Skip(count))
            }
            ("reverse", 1) => Ok(Self::Reverse),
            ("sort", 2) | ("sort", 3) => {
                let field = tokens[1].to_str().and_then(SortField::parse)
                    .context("sort field must be 'name' or 'path'")?;
                let direction = if tokens.len() == 3 {
                    tokens[2].to_str().and_then(SortDirection::parse)
                        .context("sort direction must be 'asc' or 'desc'")?
                } else {
                    SortDirection::Ascending
                };
                Ok(Self::Sort(field, direction))
            }
            ("where", _) => Ok(Self::Where(WhereExpr::parse(tokens)?)),
            _ => bail!("invalid pipeline stage. Use 'where type = file|dir', 'where name|path contains|= VALUE', 'where extension = EXT', 'where size >|>=|=|<|<= SIZE', 'where modified >|>=|=|<|<= AGE', 'and take COUNT', 'and skip COUNT', 'and reverse', 'and sort name|path [asc|desc]', 'and copy to DEST', 'and move to DEST', 'and delete [file|dir]', 'and create file|dir NAME', or 'and write file CONTENT'"),
        }
    }

    fn name(&self) -> &'static str {
        match self { Self::CopyTo(_) => "copy", Self::MoveTo(_) => "move", Self::Delete(_) => "delete", Self::Create(_, _) => "create", Self::Write(_) => "write", Self::Where(_) => "where", Self::Take(_) => "take", Self::Skip(_) => "skip", Self::Reverse => "reverse", Self::Sort(_, _) => "sort" }
    }

    fn required_input(&self) -> Option<ResourceType> {
        match self {
            Self::Create(_, _) => Some(ResourceType::Directory),
            Self::Write(_) => Some(ResourceType::File),
            Self::Delete(Some(kind)) => Some(*kind),
            Self::CopyTo(_) | Self::MoveTo(_) | Self::Delete(None) | Self::Where(_)
            | Self::Take(_) | Self::Skip(_) | Self::Reverse | Self::Sort(_, _) => None,
        }
    }

    fn known_output_types(&self, input: Option<Vec<ResourceType>>) -> Option<Vec<ResourceType>> {
        match self {
            Self::CopyTo(_) | Self::MoveTo(_) => input,
            Self::Delete(_) => Some(Vec::new()),
            Self::Create(kind, _) => Some(vec![*kind]),
            Self::Write(_) => Some(vec![ResourceType::File]),
            Self::Where(expression) => match (input, expression.known_types()) {
                (Some(types), Some(selected)) => Some(types.into_iter().filter(|kind| selected.contains(kind)).collect()),
                (Some(types), None) => Some(types),
                (None, Some(selected)) => Some(selected),
                (None, None) => None,
            },
            Self::Take(_) | Self::Skip(_) | Self::Reverse | Self::Sort(_, _) => input,
        }
    }
}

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


fn execute_config_command(action: ConfigCommand, config: &mut ConfigFile, path: &Path) -> CommandReport {
    let mut report = CommandReport::empty();
    match action {
        ConfigCommand::Set { key, value } => {
            let value = parse_typed_value(&value);
            if let Err(error) = config.set_setting(&key, value.clone()).and_then(|_| config.save(path)) {
                return CommandReport::failure(format_error(&error));
            }
            report.success(format!("Set config '{key}'"));
            report.data = Some(json!({"key": key, "value": value}));
        }
        ConfigCommand::Get { key } => match config.get_setting(&key) {
            Some(value) => {
                report.info(format!("{key} = {value}"));
                report.data = Some(json!({"key": key, "value": value}));
            }
            None => return CommandReport::failure(crate::utils::diagnostics::format_message(&format!("config key '{key}' is not set"))),
        },
        ConfigCommand::List => {
            report.info(serde_json::to_string_pretty(&config.settings).unwrap_or_else(|_| "{}".into()));
            report.data = Some(Value::Object(config.settings.clone()));
        }
        ConfigCommand::Unset { key } => {
            if !config.unset_setting(&key) {
                return CommandReport::failure(format!("config key '{key}' is not set"));
            }
            if let Err(error) = config.save(path) {
                return CommandReport::failure(format!("{error:#}"));
            }
            report.success(format!("Removed config '{key}'"));
            report.data = Some(json!({"key": key, "removed": true}));
        }
    }
    report
}

fn execute_env_command(action: EnvCommand, config: &mut ConfigFile, path: &Path) -> CommandReport {
    let mut report = CommandReport::empty();
    match action {
        EnvCommand::Set { name, value } => {
            let value = parse_typed_value(&value);
            if let Err(error) = config.set_env(&name, value.clone()).and_then(|_| config.save(path)) {
                return CommandReport::failure(format!("{error:#}"));
            }
            report.success(format!("Set bro env '{name}'"));
            report.data = Some(json!({"name": name, "value": value}));
        }
        EnvCommand::Get { name } => match config.get_env(&name) {
            Some(value) => {
                report.info(format!("{name} = {value}"));
                report.data = Some(json!({"name": name, "value": value}));
            }
            None => return CommandReport::failure(crate::utils::diagnostics::format_message(&format!("bro env '{name}' is not set"))),
        },
        EnvCommand::List => {
            report.info(serde_json::to_string_pretty(&config.env).unwrap_or_else(|_| "{}".into()));
            report.data = Some(Value::Object(config.env.clone()));
        }
        EnvCommand::Unset { name } => {
            if !config.unset_env(&name) {
                return CommandReport::failure(format!("bro env '{name}' is not set"));
            }
            if let Err(error) = config.save(path) {
                return CommandReport::failure(format!("{error:#}"));
            }
            report.success(format!("Removed bro env '{name}'"));
            report.data = Some(json!({"name": name, "removed": true}));
        }
    }
    report
}

fn split_pipeline(raw: &[OsString]) -> anyhow::Result<Vec<Vec<OsString>>> {
    let mut segments = vec![Vec::new()];
    for (index, token) in raw.iter().enumerate().skip(1) {
        if token == "and" && raw.get(index + 1).is_some_and(|next| next == "and") { bail!("empty pipeline stage between consecutive separators"); }
        if token == "where" && segments.len() == 1 && !segments[0].is_empty() { segments.push(Vec::new()); }
        let is_option_value = index > 1 && raw.get(index - 1).is_some_and(|previous| {
            matches!(previous.to_str(), Some("--cwd" | "--config" | "--exclude" | "-e"))
        });
        let next_is_stage = raw.get(index + 1).is_some_and(|next| {
            matches!(next.to_str(), Some("copy" | "move" | "delete" | "create" | "write" | "where" | "take" | "skip" | "reverse" | "sort"))
        });
        if token == "and" && !is_option_value && next_is_stage {
            if segments.last().is_some_and(Vec::is_empty) { bail!("'and' must separate two commands"); }
            segments.push(Vec::new());
        } else {
            segments.last_mut().expect("initial segment exists").push(token.clone());
        }
    }
    if segments.len() > 1 && segments.last().is_some_and(Vec::is_empty) { bail!("pipeline cannot end with 'and'"); }
    Ok(segments)
}

fn hoist_global_options(mut segments: Vec<Vec<OsString>>) -> (Vec<Vec<OsString>>, Vec<OsString>) {
    let mut globals = Vec::new();
    for segment in segments.iter_mut().skip(1) {
        let mut kept = Vec::new();
        let original = std::mem::take(segment);
        let mut iter = original.into_iter().peekable();
        while let Some(token) = iter.next() {
            let text = token.to_string_lossy();
            let takes_value = matches!(text.as_ref(), "--cwd" | "--config" | "--exclude" | "-e");
            let is_flag = matches!(text.as_ref(), "--force" | "-f" | "--recursive" | "-r" | "--verbose" | "-v" | "--quiet" | "-q" | "--yes" | "-y" | "--json" | "--dry-run" | "--exclude-defaults");
            if takes_value {
                globals.push(token);
                if let Some(value) = iter.next() { globals.push(value); }
            } else if is_flag || text.starts_with("--cwd=") || text.starts_with("--config=") || text.starts_with("--exclude=") {
                globals.push(token);
            } else {
                kept.push(token);
            }
        }
        *segment = kept;
    }
    (segments, globals)
}

fn validate_pipeline_plan(first: &Commands, stages: &[PipelineStage]) -> anyhow::Result<()> {
    let mut known_output = first.known_output_types();
    for stage in stages {
        if let (Some(resources), Some(expected)) = (&known_output, stage.required_input()) {
            if let Some(actual) = resources.iter().find(|actual| **actual != expected) {
                bail!(
                    "pipeline cannot run: '{}' requires {} input, but the preceding command is statically known to produce {} resources",
                    stage.name(),
                    expected.label(),
                    actual.label()
                );
            }
        }
        known_output = stage.known_output_types(known_output);
    }
    Ok(())
}

fn execute_pipeline(context: &AppContext, first: Commands, stages: Vec<PipelineStage>) -> anyhow::Result<CommandReport> {
    validate_pipeline_plan(&first, &stages)?;
    let mut reports: Vec<(String, CommandReport)> = Vec::with_capacity(stages.len() + 1);
    let first_name = first.name().to_string();
    let current = Application::new(context.clone_for_pipeline()).execute(first)?;
    let mut resources = resources_from_report(&current, &first_name)?;
    let mut final_output = current.output.clone();
    reports.push((first_name, current));

    for stage in stages {
        if reports.last().is_some_and(|(_, report)| report.exit_code != 0) { break; }
        if resources.is_empty() {
            let mut empty = CommandReport::empty();
            empty.info(format!("Skipped {}: the previous command produced no resources", stage.name()));
            reports.push((stage.name().to_string(), empty));
            continue;
        }
        validate_stage_input(&stage, &resources)?;
        let report = execute_pipeline_stage(context, &stage, &resources)?;
        let stage_name = stage.name().to_string();
        resources = resources_from_report(&report, &stage_name)?;
        final_output = report.output.clone();
        let failed = report.exit_code != 0;
        reports.push((stage_name, report));
        if failed { break; }
    }

    let mut combined = CommandReport::empty();
    let mut stage_data = Vec::new();
    let mut final_data = Value::Null;
    for (name, mut report) in reports {
        if report.exit_code != 0 { combined.exit_code = report.exit_code; }
        if !report.streamed {
            for message in report.messages.drain(..) {
                match message.level {
                    MessageLevel::Info => combined.info(message.text),
                    MessageLevel::Success => combined.success(message.text),
                    MessageLevel::Error => combined.error(message.text),
                }
            }
        }
        final_data = report.data.clone().unwrap_or(Value::Null);
        stage_data.push(json!({"command": name, "exit_code": report.exit_code, "data": report.data, "output": report.output}));
    }
    combined.data = Some(json!({"stages": stage_data, "result": final_data}));
    combined.output = final_output;
    Ok(combined)
}

fn validate_stage_input(stage: &PipelineStage, resources: &[ResourceRef]) -> anyhow::Result<()> {
    let expected = match stage {
        PipelineStage::Create(_, _) => Some(ResourceType::Directory),
        PipelineStage::Write(_) => Some(ResourceType::File),
        PipelineStage::Delete(Some(kind)) => Some(*kind),
        _ => None,
    };
    if let Some(expected) = expected {
        if let Some(resource) = resources.iter().find(|resource| resource.resource_type != expected) {
            bail!("{} stage requires {} input, but previous output contains {}: {}", stage.name(), expected.label(), resource.resource_type.label(), resource.path.display());
        }
    }
    Ok(())
}

fn execute_pipeline_stage(
    context: &AppContext,
    stage: &PipelineStage,
    resources: &[ResourceRef],
) -> anyhow::Result<CommandReport> {
    match stage {
        PipelineStage::Where(expression) => {
            let selected = resources.iter().filter(|resource| expression.matches(resource)).cloned().collect::<Vec<_>>();
            Ok(selection_report("where", "filtered resources using predicates".to_string(), selected))
        }
        PipelineStage::Take(count) => Ok(selection_report(
            "take", format!("first {count} resources"), resources.iter().take(*count).cloned().collect(),
        )),
        PipelineStage::Skip(count) => Ok(selection_report(
            "skip", format!("skipped first {count} resources"), resources.iter().skip(*count).cloned().collect(),
        )),
        PipelineStage::Reverse => {
            let mut selected = resources.to_vec();
            selected.reverse();
            Ok(selection_report("reverse", "reversed resource order".to_string(), selected))
        }
        PipelineStage::Sort(field, direction) => {
            let mut selected = resources.to_vec();
            selected.sort_by(|left, right| {
                let ordering = match field {
                    SortField::Name => left.path.file_name().unwrap_or_default().to_string_lossy()
                        .cmp(&right.path.file_name().unwrap_or_default().to_string_lossy()),
                    SortField::Path => left.path.to_string_lossy().cmp(&right.path.to_string_lossy()),
                };
                match direction {
                    SortDirection::Ascending => ordering,
                    SortDirection::Descending => ordering.reverse(),
                }
            });
            Ok(selection_report(
                "sort",
                format!("sorted by {} {}", field.label(), direction.label()),
                selected,
            ))
        }
        PipelineStage::CopyTo(destination) => CopyManager.execute_pipeline(
            context,
            resources.iter().map(|resource| resource.path.clone()).collect(),
            destination.clone(),
        ),
        PipelineStage::MoveTo(destination) => MoveManager.execute_pipeline(
            context,
            resources.iter().map(|resource| resource.path.clone()).collect(),
            destination.clone(),
        ),
        PipelineStage::Delete(kind) => DeleteManager.execute_pipeline(
            context,
            resources.iter().map(|resource| resource.path.clone()).collect(),
            *kind,
        ),
        PipelineStage::Create(kind, name) => CreateManager.execute_pipeline(
            context,
            resources.iter().map(|resource| resource.path.join(name)).collect(),
            *kind,
        ),
        PipelineStage::Write(content) => WriteManager.execute_pipeline(
            context,
            resources.iter().map(|resource| resource.path.clone()).collect(),
            content.clone(),
        ),
    }
}


fn selection_report(operation: &str, description: String, resources: Vec<ResourceRef>) -> CommandReport {
    let mut report = CommandReport::empty();
    report.info(format!("{}: {} resource(s)", description, resources.len()));
    report.data = Some(json!({
        "operation": operation,
        "total": resources.len(),
        "filter": if operation == "where" { Some(description.clone()) } else { None },
        "selection": description,
        "items": resources.iter().map(|resource| json!({
            "path": resource.path,
            "resource_type": resource.resource_type.label(),
        })).collect::<Vec<_>>(),
    }));
    report.output = Some(crate::output::contract::CommandOutput::filesystem(resources));
    report
}

fn resources_from_report(report: &CommandReport, command: &str) -> anyhow::Result<Vec<ResourceRef>> {
    let output = report.output.as_ref().with_context(|| {
        format!("command '{command}' did not provide the required typed filesystem output contract")
    })?;
    output.validate().with_context(|| format!("invalid output from command '{command}'"))?;
    Ok(output.resources.clone())
}

fn write_json(response: &CommandResponse) -> io::Result<()> {
    let stdout = io::stdout(); let mut output = stdout.lock();
    serde_json::to_writer_pretty(&mut output, response).map_err(io::Error::other)?;
    output.write_all(b"\n")
}

trait PipelineContextClone {
    fn clone_for_pipeline(&self) -> AppContext;
}
impl PipelineContextClone for AppContext {
    fn clone_for_pipeline(&self) -> AppContext {
        AppContext { cwd: self.cwd.clone(), config_path: self.config_path.clone(), config: self.config.clone(), env: self.env.clone(), verbose: self.verbose, quiet: self.quiet, force: self.force, recursive: self.recursive, yes: self.yes, json: self.json, dry_run: self.dry_run, excludes: self.excludes.clone(), exclude_defaults: self.exclude_defaults, ui: self.ui.clone() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::contract::CommandOutput;

    #[test]
    fn restore_accepts_an_inferred_or_explicit_destination() {
        let inferred = Cli::try_parse_from(["bro", "restore", ".bro-trash-1-2-3-notes.txt"]).unwrap();
        assert!(matches!(inferred.command, Commands::Restore(RestoreArgs { destination: None, .. })));
        let explicit = Cli::try_parse_from(["bro", "restore", ".bro-trash-1-2-3-notes.txt", "restored.txt"]).unwrap();
        assert!(matches!(explicit.command, Commands::Restore(RestoreArgs { destination: Some(_), .. })));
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
        report.output = Some(CommandOutput::filesystem([
            ResourceRef::new("/typed/path", ResourceType::Directory),
        ]));
        let resources = resources_from_report(&report, "test")?;
        assert_eq!(resources, vec![ResourceRef::new("/typed/path", ResourceType::Directory)]);
        Ok(())
    }

    #[test]
    fn pipeline_rejects_unknown_output_schema_versions() {
        let mut report = CommandReport::empty();
        report.output = Some(CommandOutput { schema_version: 999, resources: Vec::new() });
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
        assert!(matches!(stage, PipelineStage::Where(WhereExpr::Predicate(WherePredicate::Type(ResourceType::File)))));
        assert_eq!(stage.known_output_types(Some(vec![ResourceType::File, ResourceType::Directory])), Some(vec![ResourceType::File]));
        assert_eq!(stage.known_output_types(Some(vec![ResourceType::Directory])), Some(Vec::new()));
        assert_eq!(stage.known_output_types(None), Some(vec![ResourceType::File]));
    }

    #[test]
    fn where_type_inference_respects_and_or_precedence() -> anyhow::Result<()> {
        let and = WhereExpr::parse(&["where", "type", "=", "file", "and", "extension", "=", "rs"].map(OsString::from))?;
        assert_eq!(and.known_types(), Some(vec![ResourceType::File]));
        let or = WhereExpr::parse(&["where", "type", "=", "file", "or", "type", "=", "dir"].map(OsString::from))?;
        assert_eq!(or.known_types(), Some(vec![ResourceType::File, ResourceType::Directory]));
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
        assert!(expression.matches(&rust));
        assert!(!expression.matches(&notes));
        assert!(expression.matches(&readme));
        let nested=["where","(","type","=","file","or","(","name","contains","README",")",")","and","extension","=","rs"].map(OsString::from);
        assert!(WhereExpr::parse(&nested)?.matches(&rust));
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
        assert!(expression.matches(&main));
        assert!(!expression.matches(&notes));
        assert!(expression.matches(&readme));
        let size = WhereExpr::parse(&["where", "size", ">=", "1B"].map(OsString::from))?;
        assert!(size.matches(&main));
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
        assert!(newer.matches(&recent_ref));
        assert!(!newer.matches(&old_ref));
        let older=WhereExpr::parse(&["where","modified","<","7d"].map(OsString::from))?;
        assert!(!older.matches(&recent_ref));
        assert!(older.matches(&old_ref));
        let extension=WhereExpr::parse(&["where","extension","=","rs"].map(OsString::from))?;
        let directory=ResourceRef::new(temp.path().join("folder.rs"),ResourceType::Directory);
        assert!(!extension.matches(&directory));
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
        let by_name = WherePredicate::Name(MatchOperator::EndsWith, ".rs".to_string());
        let selected = resources.iter().filter(|resource| by_name.matches(resource)).collect::<Vec<_>>();
        assert_eq!(selected.len(), 2);
        let by_path = WherePredicate::Path(MatchOperator::Contains, "/docs/".to_string());
        let selected = resources.iter().filter(|resource| by_path.matches(resource)).collect::<Vec<_>>();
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
        assert_eq!(report.output.as_ref().unwrap().resources.len(), 1);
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
        let copied = &report.output.as_ref().unwrap().resources;
        assert_eq!(copied.iter().map(|item| item.path.file_name().unwrap().to_string_lossy().to_string()).collect::<Vec<_>>(), ["gamma.txt", "beta.txt"]);
        assert_eq!(std::fs::read_to_string(temp.path().join("backup/gamma.txt"))?, "gamma.txt");
        assert_eq!(std::fs::read_to_string(temp.path().join("backup/beta.txt"))?, "beta.txt");
        Ok(())
    }

    #[test]
    fn reverse_stage_changes_resource_order_and_take_zero_selects_nothing() -> anyhow::Result<()> {
        let resources = vec![
            ResourceRef::new("/workspace/a", ResourceType::File),
            ResourceRef::new("/workspace/b", ResourceType::File),
            ResourceRef::new("/workspace/c", ResourceType::File),
        ];
        let mut reversed = resources.clone();
        reversed.reverse();
        let report = selection_report("reverse", "reversed resource order".to_string(), reversed);
        assert_eq!(report.output.unwrap().resources, vec![
            ResourceRef::new("/workspace/c", ResourceType::File),
            ResourceRef::new("/workspace/b", ResourceType::File),
            ResourceRef::new("/workspace/a", ResourceType::File),
        ]);
        let empty = selection_report("take", "first 0 resources".to_string(), resources.into_iter().take(0).collect());
        assert!(empty.output.unwrap().resources.is_empty());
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
        assert_eq!(report.output.as_ref().unwrap().resources.len(), 1);
        assert_eq!(report.output.as_ref().unwrap().resources[0].resource_type, ResourceType::File);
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
        assert_eq!(output.resources.len(), 1);
        assert_eq!(output.resources[0].resource_type, ResourceType::File);
        let data = report.data.as_ref().unwrap();
        assert_eq!(data["stages"][1]["data"]["items"][0]["status"], "planned");
        assert_eq!(data["stages"][2]["data"]["items"][0]["status"], "planned");
        assert_eq!(data["stages"][2]["output"]["resources"][0]["resource_type"], "file");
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
        assert!(report.output.as_ref().unwrap().resources.is_empty());
        Ok(())
    }

    #[test]
    fn pipeline_stage_parser_accepts_resource_type_aliases() -> anyhow::Result<()> {
        let create = PipelineStage::parse(&["create", "dir", "child"].map(OsString::from))?;
        assert!(matches!(create, PipelineStage::Create(ResourceType::Directory, _)));
        let delete = PipelineStage::parse(&["delete", "directory"].map(OsString::from))?;
        assert!(matches!(delete, PipelineStage::Delete(Some(ResourceType::Directory))));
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

}



#[cfg(test)]
mod cli_parse_tests {
    use super::*;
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
}