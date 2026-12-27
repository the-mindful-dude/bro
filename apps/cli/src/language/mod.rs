//! Parser and semantic model for bro's command language.
//!
//! This module turns shell tokens into a pipeline syntax tree. It does not
//! dispatch command managers or perform command execution.

use crate::output::contract::ResourceDescriptor;
use platform::language::{
    parse_where_clause_tokens, TextRange as CoreTextRange,
    WhereExpression as CoreWhereExpression, WherePredicate as CoreWherePredicate,
};
use anyhow::{Context, bail};
use std::ffi::OsString;
use std::path::{Component, PathBuf};

#[derive(Debug, Clone, Copy)]
pub(crate) enum MatchOperator {
    Contains,
    Equals,
    StartsWith,
    EndsWith,
}

impl MatchOperator {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "contains" => Some(Self::Contains),
            "equals" => Some(Self::Equals),
            "starts-with" => Some(Self::StartsWith),
            "ends-with" => Some(Self::EndsWith),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Contains => "contains",
            Self::Equals => "=",
            Self::StartsWith => "starts-with",
            Self::EndsWith => "ends-with",
        }
    }
}


#[derive(Debug, Clone, Copy)]
pub(crate) enum SortField {
    Name,
    Path,
}

impl SortField {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "name" => Some(Self::Name),
            "path" => Some(Self::Path),
            _ => None,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Path => "path",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum SortDirection {
    Ascending,
    Descending,
}

impl SortDirection {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "asc" => Some(Self::Ascending),
            "desc" => Some(Self::Descending),
            _ => None,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Ascending => "ascending",
            Self::Descending => "descending",
        }
    }
}


#[derive(Debug, Clone, Copy)]
pub(crate) enum CompareOperator { Equal, Greater, GreaterEqual, Less, LessEqual }
impl CompareOperator {
 pub(crate) fn parse(v:&str)->Option<Self>{match v{"="|"=="=>Some(Self::Equal),">"=>Some(Self::Greater),">="=>Some(Self::GreaterEqual),"<"=>Some(Self::Less),"<="=>Some(Self::LessEqual),_=>None}}
 fn label(self)->&'static str{match self{Self::Equal=>"=",Self::Greater=>">",Self::GreaterEqual=>">=",Self::Less=>"<",Self::LessEqual=>"<="}}
}
#[derive(Debug)]
pub(crate) enum WherePredicate { Kind(String), Name(MatchOperator,String), Path(MatchOperator,String), Attribute(String,MatchOperator,String), Extension(String), Size(CompareOperator,u64), Modified(CompareOperator,std::time::Duration) }

impl WherePredicate {
 fn to_core(&self) -> CoreWherePredicate {
  let (field, operator, value) = match self {
   Self::Kind(kind) => ("type".to_owned(), "=".to_owned(), kind.clone()),
   Self::Name(op, value) => ("name".to_owned(), op.label().to_owned(), value.clone()),
   Self::Path(op, value) => ("location".to_owned(), op.label().to_owned(), value.clone()),
   Self::Attribute(key, op, value) => (format!("attribute.{key}"), op.label().to_owned(), value.clone()),
   Self::Extension(value) => ("extension".to_owned(), "=".to_owned(), value.clone()),
   Self::Size(op, value) => ("size".to_owned(), op.label().to_owned(), value.to_string()),
   Self::Modified(op, value) => ("modified".to_owned(), op.label().to_owned(), format!("{}s", value.as_secs())),
  };
  CoreWherePredicate { field, operator, value, range: CoreTextRange::default() }
 }

}

#[derive(Debug)]
pub(crate) enum WhereExpr {
    Predicate(WherePredicate),
    And(Box<WhereExpr>, Box<WhereExpr>),
    Or(Box<WhereExpr>, Box<WhereExpr>),
    Group(Box<WhereExpr>),
}

impl WhereExpr {
    fn from_core(expression: CoreWhereExpression) -> anyhow::Result<Self> {
        Ok(match expression {
            CoreWhereExpression::Predicate(predicate) => {
                let value = predicate.value;
                match predicate.field.as_str() {
                    "type" => Self::Predicate(WherePredicate::Kind(normalize_kind(&value))),
                    "name" => Self::Predicate(WherePredicate::Name(
                        parse_match_operator(&predicate.operator)?, value,
                    )),
                    "path" | "location" => Self::Predicate(WherePredicate::Path(
                        parse_match_operator(&predicate.operator)?, value,
                    )),
                    field if field.starts_with("attribute.") => Self::Predicate(
                        WherePredicate::Attribute(
                            field.trim_start_matches("attribute.").to_owned(),
                            parse_match_operator(&predicate.operator)?,
                            value,
                        ),
                    ),
                    "extension" => Self::Predicate(WherePredicate::Extension(
                        value.trim_start_matches('.').to_owned(),
                    )),
                    "size" => Self::Predicate(WherePredicate::Size(
                        CompareOperator::parse(&predicate.operator)
                            .context("unsupported size comparison operator")?,
                        parse_size(&value)?,
                    )),
                    "modified" => Self::Predicate(WherePredicate::Modified(
                        CompareOperator::parse(&predicate.operator)
                            .context("unsupported modified comparison operator")?,
                        parse_age(&value)?,
                    )),
                    field => bail!("unsupported shared where field '{field}'"),
                }
            }
            CoreWhereExpression::And { left, right, .. } => Self::And(
                Box::new(Self::from_core(*left)?),
                Box::new(Self::from_core(*right)?),
            ),
            CoreWhereExpression::Or { left, right, .. } => Self::Or(
                Box::new(Self::from_core(*left)?),
                Box::new(Self::from_core(*right)?),
            ),
            CoreWhereExpression::Group { expression, .. } => {
                Self::Group(Box::new(Self::from_core(*expression)?))
            }
        })
    }

    fn to_core(&self) -> CoreWhereExpression {
        match self {
            Self::Predicate(predicate) => CoreWhereExpression::Predicate(predicate.to_core()),
            Self::And(left, right) => CoreWhereExpression::And {
                left: Box::new(left.to_core()),
                right: Box::new(right.to_core()),
                range: CoreTextRange::default(),
            },
            Self::Or(left, right) => CoreWhereExpression::Or {
                left: Box::new(left.to_core()),
                right: Box::new(right.to_core()),
                range: CoreTextRange::default(),
            },
            Self::Group(expression) => CoreWhereExpression::Group {
                expression: Box::new(expression.to_core()),
                range: CoreTextRange::default(),
            },
        }
    }

    pub(crate) fn matches(&self, resource: &ResourceDescriptor) -> bool {
        self.to_core().matches(resource)
    }

    pub(crate) fn known_types(&self) -> Option<Vec<String>> {
        match self {
            Self::Predicate(WherePredicate::Kind(kind)) => Some(vec![kind.clone()]),
            Self::Predicate(_) => None,
            Self::Group(expression) => expression.known_types(),
            Self::And(left, right) => match (left.known_types(), right.known_types()) {
                (Some(a), Some(b)) => Some(a.into_iter().filter(|kind| b.contains(kind)).collect()),
                (Some(a), None) | (None, Some(a)) => Some(a),
                (None, None) => None,
            },
            Self::Or(left, right) => match (left.known_types(), right.known_types()) {
                (Some(a), Some(b)) => {
                    let mut values = a;
                    for kind in b {
                        if !values.contains(&kind) { values.push(kind); }
                    }
                    Some(values)
                }
                _ => None,
            },
        }
    }

    pub(crate) fn parse(tokens: &[OsString]) -> anyhow::Result<Self> {
        use platform::language::{builtin_pipeline_catalog, parse_command_tokens};

        let command = tokens.first().and_then(|token| token.to_str()).unwrap_or_default();
        if command == "where" {
            return Ok(Self::Where(WhereExpr::parse(tokens)?));
        }

        // Validate syntax through the language-owned command catalog. Keep
        // original OsString values for path-bearing arguments so Unix paths
        // that are not UTF-8 remain usable by the filesystem adapter.
        let normalized = tokens.iter()
            .map(|token| token.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        let invocation = parse_command_tokens(&normalized, &builtin_pipeline_catalog())
            .map_err(|diagnostics| anyhow::Error::msg(
                diagnostics.into_iter()
                    .map(|diagnostic| format!("{}: {}", diagnostic.code, diagnostic.message))
                    .collect::<Vec<_>>()
                    .join("; "),
            ))?;

        match invocation.canonical_command.as_str() {
            "copy" => Ok(Self::CopyTo(PathBuf::from(tokens[2].clone()))),
            "move" => Ok(Self::MoveTo(PathBuf::from(tokens[2].clone()))),
            "delete" => {
                let kind = tokens.get(1)
                    .map(|token| token.to_str().context("delete resource kind must be valid UTF-8"))
                    .transpose()?
                    .map(normalize_kind);
                Ok(Self::Delete(kind))
            }
            "create" => {
                let raw_kind = tokens[1].to_str()
                    .context("create resource kind must be valid UTF-8")?;
                let kind = normalize_kind(raw_kind);
                let name = PathBuf::from(tokens[2].clone());
                if name.is_absolute() || name.components().count() != 1
                    || !matches!(name.components().next(), Some(Component::Normal(_)))
                {
                    bail!("pipeline create expects a single child name, not a path: {}", name.display());
                }
                Ok(Self::Create(kind, name))
            }
            "write" => {
                let content = tokens[2].to_str()
                    .context("write pipeline content must be valid UTF-8")?;
                Ok(Self::Write(content.to_owned()))
            }
            "take" => {
                let count = invocation.arguments[0].value.parse::<usize>()
                    .context("take count must be a non-negative integer")?;
                Ok(Self::Take(count))
            }
            "skip" => {
                let count = invocation.arguments[0].value.parse::<usize>()
                    .context("skip count must be a non-negative integer")?;
                Ok(Self::Skip(count))
            }
            "reverse" => Ok(Self::Reverse),
            "sort" => {
                let field = SortField::parse(&invocation.arguments[0].value)
                    .context("sort field must be 'name' or 'path'")?;
                let direction = invocation.arguments.get(1)
                    .map(|argument| SortDirection::parse(&argument.value)
                        .context("sort direction must be 'asc' or 'desc'"))
                    .transpose()?
                    .unwrap_or(SortDirection::Ascending);
                Ok(Self::Sort(field, direction))
            }
            other => bail!("unsupported pipeline command schema '{other}'"),
        }
    }

    pub(crate) fn name(&self) -> &'static str {
        match self { Self::CopyTo(_) => "copy", Self::MoveTo(_) => "move", Self::Delete(_) => "delete", Self::Create(_, _) => "create", Self::Write(_) => "write", Self::Where(_) => "where", Self::Take(_) => "take", Self::Skip(_) => "skip", Self::Reverse => "reverse", Self::Sort(_, _) => "sort" }
    }

    pub(crate) fn required_input(&self) -> Option<String> {
        match self {
            Self::Create(_, _) => Some("directory".to_owned()),
            Self::Write(_) => Some("file".to_owned()),
            Self::Delete(Some(kind)) => Some(kind.clone()),
            Self::CopyTo(_) | Self::MoveTo(_) | Self::Delete(None) | Self::Where(_)
            | Self::Take(_) | Self::Skip(_) | Self::Reverse | Self::Sort(_, _) => None,
        }
    }

    pub(crate) fn known_output_types(&self, input: Option<Vec<String>>) -> Option<Vec<String>> {
        match self {
            Self::CopyTo(_) | Self::MoveTo(_) => input,
            Self::Delete(_) => Some(Vec::new()),
            Self::Create(kind, _) => Some(vec![kind.clone()]),
            Self::Write(_) => Some(vec!["file".to_owned()]),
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

pub(crate) fn split_pipeline(raw: &[OsString]) -> anyhow::Result<Vec<Vec<OsString>>> {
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

pub(crate) fn hoist_global_options(mut segments: Vec<Vec<OsString>>) -> (Vec<Vec<OsString>>, Vec<OsString>) {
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

