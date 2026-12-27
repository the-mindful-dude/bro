//! Source-text front end for editor and embedded consumers.
//!
//! The CLI may tokenize shell arguments before calling its compatibility
//! parser. Editor clients should use this module directly: offsets are UTF-8
//! byte offsets, tokens retain source ranges, and incomplete input is reported
//! as diagnostics rather than treated as a process-level failure.

use crate::resource::ResourceDescriptor;

/// Target-neutral composition IR and replaceable code-generation contracts.
#[path = "language/ir.rs"]
pub mod ir;
use serde::{Deserialize, Serialize};

/// Half-open UTF-8 byte range in the original source buffer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextRange {
    pub start: usize,
    pub end: usize,
}

impl TextRange {
    pub fn new(start: usize, end: usize) -> Self { Self { start, end } }
    pub fn is_empty(self) -> bool { self.start == self.end }
    pub fn contains(self, offset: usize) -> bool { self.start <= offset && offset <= self.end }
}

/// Diagnostic severity emitted by the source front end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity { Error, Warning, Information }

/// Structured, source-aware language diagnostic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    pub code: String,
    pub severity: Severity,
    pub message: String,
    pub range: TextRange,
    pub help: Option<String>,
}

impl Diagnostic {
    pub fn error(code: &str, message: impl Into<String>, range: TextRange, help: Option<&str>) -> Self {
        Self {
            code: code.to_owned(),
            severity: Severity::Error,
            message: message.into(),
            range,
            help: help.map(str::to_owned),
        }
    }
}

/// Lexical category. Words retain their spelling; quoted strings expose their
/// decoded value while preserving their exact source range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenKind {
    Word,
    String,
    LeftParen,
    RightParen,
    Equal,
    Greater,
    GreaterEqual,
    Less,
    LessEqual,
    NotEqual,
}

/// A token and its exact range in the source buffer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Token {
    pub kind: TokenKind,
    pub value: String,
    pub range: TextRange,
}

/// Result of lexing a source buffer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LexResult {
    pub tokens: Vec<Token>,
    pub diagnostics: Vec<Diagnostic>,
}

/// Lex source text without shell expansion or filesystem interpretation.
pub fn lex(source: &str) -> LexResult {
    let mut tokens = Vec::new();
    let mut diagnostics = Vec::new();
    let mut cursor = 0;
    let bytes = source.as_bytes();

    while cursor < bytes.len() {
        let ch = source[cursor..].chars().next().expect("cursor is a character boundary");
        if ch.is_whitespace() {
            cursor += ch.len_utf8();
            continue;
        }

        let start = cursor;
        let punctuation = match ch {
            '(' => Some((TokenKind::LeftParen, "(".to_owned(), ch.len_utf8())),
            ')' => Some((TokenKind::RightParen, ")".to_owned(), ch.len_utf8())),
            '=' if bytes.get(cursor + 1) == Some(&b'=') => Some((TokenKind::Equal, "==".to_owned(), 2)),
            '=' => Some((TokenKind::Equal, "=".to_owned(), ch.len_utf8())),
            '>' if bytes.get(cursor + 1) == Some(&b'=') => Some((TokenKind::GreaterEqual, ">=".to_owned(), 2)),
            '>' => Some((TokenKind::Greater, ">".to_owned(), ch.len_utf8())),
            '<' if bytes.get(cursor + 1) == Some(&b'=') => Some((TokenKind::LessEqual, "<=".to_owned(), 2)),
            '<' => Some((TokenKind::Less, "<".to_owned(), ch.len_utf8())),
            '!' if bytes.get(cursor + 1) == Some(&b'=') => Some((TokenKind::NotEqual, "!=".to_owned(), 2)),
            _ => None,
        };
        if let Some((kind, value, width)) = punctuation {
            cursor += width;
            tokens.push(Token { kind, value, range: TextRange::new(start, cursor) });
            continue;
        }

        if ch == '"' || ch == '\'' {
            let quote = ch;
            cursor += ch.len_utf8();
            let mut value = String::new();
            let mut terminated = false;
            while cursor < bytes.len() {
                let current = source[cursor..].chars().next().expect("cursor is a character boundary");
                cursor += current.len_utf8();
                if current == quote {
                    terminated = true;
                    break;
                }
                if current == '\\' {
                    if cursor >= bytes.len() { break; }
                    let escaped = source[cursor..].chars().next().expect("cursor is a character boundary");
                    cursor += escaped.len_utf8();
                    match escaped {
                        'n' => value.push('\n'),
                        'r' => value.push('\r'),
                        't' => value.push('\t'),
                        '\\' => value.push('\\'),
                        '"' => value.push('"'),
                        '\'' => value.push('\''),
                        other => { value.push('\\'); value.push(other); }
                    }
                } else {
                    value.push(current);
                }
            }
            let range = TextRange::new(start, cursor);
            if !terminated {
                diagnostics.push(Diagnostic::error(
                    "LEX_UNTERMINATED_STRING",
                    "unterminated quoted string",
                    range,
                    Some("Add the matching closing quote."),
                ));
            }
            tokens.push(Token { kind: TokenKind::String, value, range });
            continue;
        }

        // Keep equals signs inside option tokens so --name=value and -n=value
        // remain one syntactic argument. Comparison operators outside option
        // spellings continue to be emitted as punctuation tokens.
        let option_token = ch == '-' && (
            source[start..].starts_with("--")
                || source[start..].chars().nth(1).is_some_and(|next| next.is_ascii_alphabetic())
        );
        while cursor < bytes.len() {
            let current = source[cursor..].chars().next().expect("cursor is a character boundary");
            if current.is_whitespace()
                || matches!(current, '(' | ')' | '>' | '<' | '!' | '"' | '\'')
                || (current == '=' && !option_token)
            {
                break;
            }
            cursor += current.len_utf8();
        }
        if cursor == start {
            cursor += ch.len_utf8();
            diagnostics.push(Diagnostic::error(
                "LEX_UNEXPECTED_CHARACTER",
                format!("unexpected character '{ch}'"),
                TextRange::new(start, cursor),
                Some("Remove the character or quote it as part of an argument."),
            ));
        } else {
            tokens.push(Token {
                kind: TokenKind::Word,
                value: source[start..cursor].to_owned(),
                range: TextRange::new(start, cursor),
            });
        }
    }

    LexResult { tokens, diagnostics }
}

/// One syntactic pipeline stage. This first source parser intentionally keeps
/// command-specific arguments as tokens; semantic validation is layered on
/// top of this stable, span-preserving representation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineStage {
    pub command: String,
    pub tokens: Vec<Token>,
    pub range: TextRange,
    pub expression: Option<WhereExpression>,
}

/// Parsed source document with recoverable diagnostics.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Document {
    pub stages: Vec<PipelineStage>,
    pub diagnostics: Vec<Diagnostic>,
}

/// One provider-neutral predicate in a `where` expression.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WherePredicate {
    pub field: String,
    pub operator: String,
    pub value: String,
    pub range: TextRange,
}

/// Boolean `where` expression. AND has higher precedence than OR.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WhereExpression {
    Predicate(WherePredicate),
    And { left: Box<WhereExpression>, right: Box<WhereExpression>, range: TextRange },
    Or { left: Box<WhereExpression>, right: Box<WhereExpression>, range: TextRange },
    Group { expression: Box<WhereExpression>, range: TextRange },
}

impl WhereExpression {
    pub fn range(&self) -> TextRange {
        match self {
            Self::Predicate(predicate) => predicate.range,
            Self::And { range, .. } | Self::Or { range, .. } | Self::Group { range, .. } => *range,
        }
    }

    /// Evaluate this expression against provider-neutral resource metadata.
    ///
    /// Filesystem-only fields such as extension, size, and modified are matched
    /// only when the provider supplies the corresponding attributes.
    pub fn matches(&self, resource: &ResourceDescriptor) -> bool {
        match self {
            Self::Predicate(predicate) => predicate.matches(resource),
            Self::And { left, right, .. } => left.matches(resource) && right.matches(resource),
            Self::Or { left, right, .. } => left.matches(resource) || right.matches(resource),
            Self::Group { expression, .. } => expression.matches(resource),
        }
    }
}

impl WherePredicate {
    fn matches(&self, resource: &ResourceDescriptor) -> bool {
        match self.field.as_str() {
            "type" => compare_text(resource.kind.as_str(), &self.operator, &self.value),
            "name" => resource.attributes.get("name").and_then(serde_json::Value::as_str)
                .is_some_and(|actual| compare_text(actual, &self.operator, &self.value)),
            "location" | "path" => resource.location.as_deref()
                .is_some_and(|actual| compare_text(actual, &self.operator, &self.value)),
            "extension" => resource.attributes.get("extension").and_then(serde_json::Value::as_str)
                .is_some_and(|actual| compare_text(actual, &self.operator, self.value.trim_start_matches('.'))),
            "size" => resource.attributes.get("size_bytes").and_then(serde_json::Value::as_u64)
                .zip(parse_size_bytes(&self.value))
                .is_some_and(|(actual, expected)| compare_number(actual, &self.operator, expected)),
            "modified" => resource.attributes.get("modified_age_seconds").and_then(serde_json::Value::as_u64)
                .zip(parse_age_seconds(&self.value))
                .is_some_and(|(actual, expected)| match self.operator.as_str() {
                    "=" => actual.abs_diff(expected) <= 1,
                    "!=" => actual.abs_diff(expected) > 1,
                    ">" => actual < expected,
                    ">=" => actual <= expected,
                    "<" => actual > expected,
                    "<=" => actual >= expected,
                    _ => false,
                }),
            field if field.starts_with("attribute.") => {
                let key = field.trim_start_matches("attribute.");
                !key.is_empty() && resource.attributes.get(key).and_then(serde_json::Value::as_str)
                    .is_some_and(|actual| compare_text(actual, &self.operator, &self.value))
            }
            _ => false,
        }
    }
}

fn compare_text(actual: &str, operator: &str, expected: &str) -> bool {
    match operator {
        "=" | "==" => actual == expected,
        "!=" => actual != expected,
        "contains" => actual.contains(expected),
        "starts-with" => actual.starts_with(expected),
        "ends-with" => actual.ends_with(expected),
        _ => false,
    }
}

fn compare_number(actual: u64, operator: &str, expected: u64) -> bool {
    match operator {
        "=" | "==" => actual == expected,
        "!=" => actual != expected,
        ">" => actual > expected,
        ">=" => actual >= expected,
        "<" => actual < expected,
        "<=" => actual <= expected,
        _ => false,
    }
}

fn parse_size_bytes(raw: &str) -> Option<u64> {
    let value = raw.trim();
    let split = value.find(|ch: char| !ch.is_ascii_digit()).unwrap_or(value.len());
    let amount = value[..split].parse::<u64>().ok()?;
    let multiplier = match value[split..].trim().to_ascii_lowercase().as_str() {
        "" | "b" => 1,
        "k" | "kb" => 1_000,
        "m" | "mb" => 1_000_000,
        "g" | "gb" => 1_000_000_000,
        "kib" => 1_024,
        "mib" => 1_048_576,
        "gib" => 1_073_741_824,
        _ => return None,
    };
    amount.checked_mul(multiplier)
}

fn parse_age_seconds(raw: &str) -> Option<u64> {
    let value = raw.trim();
    let split = value.find(|ch: char| !ch.is_ascii_digit()).unwrap_or(value.len());
    let amount = value[..split].parse::<u64>().ok()?;
    let multiplier = match value[split..].to_ascii_lowercase().as_str() {
        "s" | "sec" | "secs" => 1,
        "m" | "min" | "mins" => 60,
        "h" | "hr" | "hrs" => 3_600,
        "d" | "day" | "days" => 86_400,
        "w" | "week" | "weeks" => 604_800,
        _ => return None,
    };
    amount.checked_mul(multiplier)
}

struct WhereParser<'a> {
    tokens: &'a [Token],
    index: usize,
}

impl WhereParser<'_> {
    fn peek(&self) -> Option<&Token> { self.tokens.get(self.index) }

    fn peek_word(&self, value: &str) -> bool {
        self.peek().is_some_and(|token| is_word(token, value))
    }

    fn parse_or(&mut self) -> Result<WhereExpression, Diagnostic> {
        let mut expression = self.parse_and()?;
        while self.peek_word("or") {
            self.index += 1;
            let right = self.parse_and()?;
            let range = TextRange::new(expression.range().start, right.range().end);
            expression = WhereExpression::Or {
                left: Box::new(expression),
                right: Box::new(right),
                range,
            };
        }
        Ok(expression)
    }

    fn parse_and(&mut self) -> Result<WhereExpression, Diagnostic> {
        let mut expression = self.parse_primary()?;
        while self.peek_word("and") {
            self.index += 1;
            let right = self.parse_primary()?;
            let range = TextRange::new(expression.range().start, right.range().end);
            expression = WhereExpression::And {
                left: Box::new(expression),
                right: Box::new(right),
                range,
            };
        }
        Ok(expression)
    }

    fn parse_primary(&mut self) -> Result<WhereExpression, Diagnostic> {
        if self.peek().is_some_and(|token| token.kind == TokenKind::LeftParen) {
            let open = self.peek().expect("checked above").range;
            self.index += 1;
            let expression = self.parse_or()?;
            let Some(close) = self.peek().filter(|token| token.kind == TokenKind::RightParen) else {
                return Err(Diagnostic::error(
                    "PARSE_WHERE_UNCLOSED_GROUP",
                    "unclosed '(' in where expression",
                    open,
                    Some("Add a matching ')' to close this expression group."),
                ));
            };
            let range = TextRange::new(open.start, close.range.end);
            self.index += 1;
            return Ok(WhereExpression::Group { expression: Box::new(expression), range });
        }

        let Some(field) = self.peek().filter(|token| token.kind == TokenKind::Word) else {
            let range = self.peek().map(|token| token.range).unwrap_or_default();
            return Err(Diagnostic::error(
                "PARSE_WHERE_EXPECTED_FIELD",
                "expected a predicate field in where expression",
                range,
                Some("Use a field such as type, name, location, or attribute.KEY."),
            ));
        };
        let field = field.clone();
        self.index += 1;

        let Some(operator) = self.peek().cloned() else {
            return Err(Diagnostic::error(
                "PARSE_WHERE_EXPECTED_OPERATOR",
                "where predicate is missing an operator",
                field.range,
                Some("Add an operator such as =, contains, starts-with, or >."),
            ));
        };
        let operator_text = match operator.kind {
            TokenKind::Equal => "=",
            TokenKind::NotEqual => "!=",
            TokenKind::Greater => ">",
            TokenKind::GreaterEqual => ">=",
            TokenKind::Less => "<",
            TokenKind::LessEqual => "<=",
            TokenKind::Word if matches!(operator.value.as_str(), "equals" | "contains" | "starts-with" | "ends-with") => {
                if operator.value == "equals" { "=" } else { operator.value.as_str() }
            },
            _ => {
                return Err(Diagnostic::error(
                    "PARSE_WHERE_INVALID_OPERATOR",
                    "unsupported where predicate operator",
                    operator.range,
                    Some("Use =, !=, >, >=, <, <=, contains, starts-with, or ends-with."),
                ));
            }
        }.to_owned();
        self.index += 1;

        let Some(value) = self.peek().filter(|token| matches!(token.kind, TokenKind::Word | TokenKind::String)) else {
            let range = self.peek().map(|token| token.range).unwrap_or(operator.range);
            return Err(Diagnostic::error(
                "PARSE_WHERE_EXPECTED_VALUE",
                "where predicate is missing a value",
                range,
                Some("Add a value after the predicate operator."),
            ));
        };
        let value = value.clone();
        self.index += 1;
        let range = TextRange::new(field.range.start, value.range.end);
        Ok(WhereExpression::Predicate(WherePredicate {
            field: field.value,
            operator: operator_text,
            value: value.value,
            range,
        }))
    }
}

/// Parse an already shell-tokenized where clause using the authoritative
/// language grammar. This is the compatibility bridge for hosts that receive
/// argument vectors rather than source text; it does not implement a second
/// predicate grammar.
pub fn parse_where_clause_tokens(values: &[String]) -> Result<WhereExpression, Vec<Diagnostic>> {
    let mut offset = 0usize;
    let tokens = values.iter().map(|value| {
        let kind = match value.as_str() {
            "(" => TokenKind::LeftParen,
            ")" => TokenKind::RightParen,
            "=" | "==" => TokenKind::Equal,
            "!=" => TokenKind::NotEqual,
            ">" => TokenKind::Greater,
            ">=" => TokenKind::GreaterEqual,
            "<" => TokenKind::Less,
            "<=" => TokenKind::LessEqual,
            _ => TokenKind::Word,
        };
        let start = offset;
        offset += value.len();
        let token = Token {
            kind,
            value: value.clone(),
            range: TextRange::new(start, offset),
        };
        offset += 1;
        token
    }).collect::<Vec<_>>();

    let expression = parse_where_expression(&tokens).map_err(|diagnostic| vec![diagnostic])?;
    let mut diagnostics = Vec::new();
    validate_where_semantics(&expression, &mut diagnostics);
    if diagnostics.is_empty() { Ok(expression) } else { Err(diagnostics) }
}

fn parse_where_expression(tokens: &[Token]) -> Result<WhereExpression, Diagnostic> {
    let Some(keyword) = tokens.first() else {
        return Err(Diagnostic::error(
            "PARSE_WHERE_EMPTY",
            "where clause is missing its expression",
            TextRange::default(),
            Some("Add a predicate, for example 'where type = file'."),
        ));
    };
    let expression_tokens = &tokens[1..];
    if expression_tokens.is_empty() {
        return Err(Diagnostic::error(
            "PARSE_WHERE_EMPTY",
            "where clause is missing its expression",
            keyword.range,
            Some("Add a predicate, for example 'where type = file'."),
        ));
    }
    let mut parser = WhereParser { tokens: expression_tokens, index: 0 };
    let expression = parser.parse_or()?;
    if let Some(unexpected) = parser.peek() {
        return Err(Diagnostic::error(
            "PARSE_WHERE_UNEXPECTED_TOKEN",
            format!("unexpected token '{}' in where expression", unexpected.value),
            unexpected.range,
            Some("Check the predicate value, boolean connector, and parentheses."),
        ));
    }
    Ok(expression)
}

const PIPELINE_COMMANDS: &[&str] = &[
    "copy", "move", "delete", "create", "write", "where", "take", "skip", "reverse", "sort",
];

fn is_word(token: &Token, expected: &str) -> bool {
    token.kind == TokenKind::Word && token.value == expected
}

fn validate_where_semantics(expression: &WhereExpression, diagnostics: &mut Vec<Diagnostic>) {
    match expression {
        WhereExpression::Predicate(predicate) => {
            let field = predicate.field.as_str();
            if predicate.value.trim().is_empty() {
                diagnostics.push(Diagnostic::error(
                    "SEM_EMPTY_WHERE_VALUE",
                    "where predicate value cannot be empty",
                    predicate.range,
                    Some("Provide a non-empty value after the predicate operator."),
                ));
                return;
            }
            let known = matches!(
                field,
                "type" | "name" | "location" | "path" | "extension" | "size" | "modified"
            ) || field.starts_with("attribute.");
            if !known {
                diagnostics.push(Diagnostic::error(
                    "SEM_UNKNOWN_WHERE_FIELD",
                    format!("unknown where field '{field}'"),
                    predicate.range,
                    Some("Use type, name, location, attribute.KEY, extension, size, or modified."),
                ));
                return;
            }
            if field == "attribute." {
                diagnostics.push(Diagnostic::error(
                    "SEM_EMPTY_ATTRIBUTE_KEY",
                    "provider attribute predicate is missing its key",
                    predicate.range,
                    Some("Name the provider-defined attribute, for example attribute.status = running."),
                ));
                return;
            }
            let numeric = matches!(field, "size" | "modified");
            let numeric_operator = matches!(predicate.operator.as_str(), "=" | "!=" | ">" | ">=" | "<" | "<=");
            let text_operator = matches!(
                predicate.operator.as_str(),
                "=" | "!=" | "contains" | "starts-with" | "ends-with"
            );
            if (numeric && !numeric_operator) || (!numeric && !text_operator) {
                diagnostics.push(Diagnostic::error(
                    "SEM_INVALID_WHERE_OPERATOR",
                    format!("operator '{}' is not valid for the '{field}' field", predicate.operator),
                    predicate.range,
                    Some(if numeric {
                        "Use =, !=, >, >=, <, or <= for numeric metadata."
                    } else {
                        "Use =, !=, contains, starts-with, or ends-with for text metadata."
                    }),
                ));
                return;
            }
            if field == "size" && parse_size_bytes(&predicate.value).is_none() {
                diagnostics.push(Diagnostic::error(
                    "SEM_INVALID_SIZE_VALUE",
                    format!("'{}' is not a valid size value", predicate.value),
                    predicate.range,
                    Some("Use a non-negative size such as 512B, 10KB, or 2MiB."),
                ));
            } else if field == "modified" && parse_age_seconds(&predicate.value).is_none() {
                diagnostics.push(Diagnostic::error(
                    "SEM_INVALID_AGE_VALUE",
                    format!("'{}' is not a valid age value", predicate.value),
                    predicate.range,
                    Some("Use an age such as 30s, 15m, 2h, 7d, or 1w."),
                ));
            }
        }
        WhereExpression::And { left, right, .. }
        | WhereExpression::Or { left, right, .. } => {
            validate_where_semantics(left, diagnostics);
            validate_where_semantics(right, diagnostics);
        }
        WhereExpression::Group { expression, .. } => {
            validate_where_semantics(expression, diagnostics);
        }
    }
}

/// Parse a Bro source buffer into span-aware pipeline stages.
///
/// Bro's existing shorthand syntax is retained. A `where` clause starts a
/// filter stage after the initial command; subsequent `and COMMAND` pairs
/// start pipeline stages only when COMMAND is a recognized stage keyword.
pub fn parse(source: &str) -> Document {
    let lexed = lex(source);
    let mut diagnostics = lexed.diagnostics;
    if lexed.tokens.is_empty() {
        return Document {
            stages: Vec::new(),
            diagnostics: {
                diagnostics.push(Diagnostic::error(
                    "PARSE_EMPTY_DOCUMENT",
                    "expected a Bro command",
                    TextRange::default(),
                    Some("Start with a command such as 'find file src/' or 'list dir .'."),
                ));
                diagnostics
            },
        };
    }

    let mut groups: Vec<Vec<Token>> = vec![Vec::new()];
    let mut parenthesis_depth = 0usize;
    for (index, token) in lexed.tokens.iter().enumerate() {
        let previous_group_has_tokens = groups.last().is_some_and(|group| !group.is_empty());
        let next_is_stage = lexed.tokens.get(index + 1).is_some_and(|next| {
            next.kind == TokenKind::Word && PIPELINE_COMMANDS.contains(&next.value.as_str())
        });
        let starts_where = parenthesis_depth == 0
            && is_word(token, "where")
            && groups.len() == 1
            && previous_group_has_tokens;
        let starts_pipeline_stage = parenthesis_depth == 0
            && is_word(token, "and")
            && next_is_stage
            && previous_group_has_tokens;

        if starts_where {
            groups.push(vec![token.clone()]);
        } else if starts_pipeline_stage {
            groups.push(Vec::new());
        } else {
            groups.last_mut().expect("initial group exists").push(token.clone());
        }
        match token.kind {
            TokenKind::LeftParen => parenthesis_depth += 1,
            TokenKind::RightParen => parenthesis_depth = parenthesis_depth.saturating_sub(1),
            _ => {}
        }
    }

    let mut stages = Vec::new();
    for group in groups {
        if group.is_empty() { continue; }
        let Some(first) = group.first() else { continue; };
        let range = TextRange::new(
            first.range.start,
            group.last().expect("nonempty group").range.end,
        );
        if first.kind != TokenKind::Word {
            diagnostics.push(Diagnostic::error(
                "PARSE_EXPECTED_COMMAND",
                "expected a command name",
                first.range,
                Some("Begin each stage with a command keyword."),
            ));
            continue;
        }
        let expression = if first.value == "where" {
            match parse_where_expression(&group) {
                Ok(expression) => Some(expression),
                Err(diagnostic) => {
                    diagnostics.push(diagnostic);
                    None
                }
            }
        } else {
            None
        };
        stages.push(PipelineStage {
            command: first.value.clone(),
            tokens: group,
            range,
            expression,
        });
    }

    if let Some(last) = lexed.tokens.last() {
        if is_word(last, "and") {
            diagnostics.push(Diagnostic::error(
                "PARSE_TRAILING_PIPELINE_SEPARATOR",
                "pipeline cannot end with 'and'",
                last.range,
                Some("Add a pipeline command after 'and', or remove the separator."),
            ));
        }
    }

    Document { stages, diagnostics }
}

/// Convert a byte offset to a zero-based (line, UTF-8 byte-column) position.
/// Offsets inside a multi-byte character are rounded down to its start.
pub fn line_column(source: &str, offset: usize) -> (usize, usize) {
    let mut bounded = offset.min(source.len());
    while !source.is_char_boundary(bounded) { bounded -= 1; }
    let prefix = &source[..bounded];
    let line = prefix.bytes().filter(|byte| *byte == b'\n').count();
    let column = prefix.rsplit('\n').next().unwrap_or_default().len();
    (line, column)
}


/// Convert a zero-based line and UTF-8 byte column to a safe source offset.
///
/// Out-of-range lines and columns are clamped to the end of the nearest valid
/// line. Columns that land inside a multi-byte character are rounded down.
pub fn offset_at_line_column(source: &str, line: usize, column: usize) -> usize {
    let mut line_start = 0usize;
    let mut current_line = 0usize;
    for (index, byte) in source.bytes().enumerate() {
        if current_line == line { break; }
        if byte == b'\n' {
            current_line += 1;
            line_start = index + 1;
        }
    }
    if current_line < line {
        return source.len();
    }
    let line_end = source[line_start..]
        .find('\n')
        .map(|relative| line_start + relative)
        .unwrap_or(source.len());
    let mut offset = line_start + column.min(line_end - line_start);
    while !source.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

/// Completion category suitable for editor clients.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompletionKind { Command, Keyword, Field, Operator, Value, Flag }

/// A completion candidate and the exact range it replaces.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompletionItem {
    pub label: String,
    pub insert_text: String,
    pub detail: String,
    pub kind: CompletionKind,
    pub replace_range: TextRange,
}

/// Hover documentation for the token at a source position.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HoverInfo {
    pub range: TextRange,
    pub contents: String,
}

/// Provider-supplied completion data for editor integrations.
///
/// Values are suggestions only; they never alter parsing or execution
/// semantics. Providers can populate resource kinds and public metadata values
/// without teaching the language service provider-specific schemas.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompletionContext {
    pub resource_kinds: Vec<String>,
    pub attribute_names: Vec<String>,
    pub attribute_values: std::collections::BTreeMap<String, Vec<String>>,
}

/// Stateless language service shared by CLI integrations and editor clients.
///
/// All cursor offsets and replacement ranges are UTF-8 byte positions.
#[derive(Debug, Clone, Copy, Default)]
pub struct LanguageService;

impl LanguageService {
    /// Analyze a complete or incomplete source buffer, including command and
    /// predicate semantics. Incomplete constructs remain recoverable and are
    /// diagnosed only when enough syntax exists to identify the mistake.
    pub fn analyze(&self, source: &str) -> Document {
        let mut document = parse(source);
        const COMMANDS: &[&str] = &[
            "create", "copy", "move", "delete", "find", "list", "write",
            "restore", "recover", "config", "env", "completions",
            "where", "take", "skip", "reverse", "sort",
        ];
        for stage in &document.stages {
            if !COMMANDS.contains(&stage.command.as_str()) {
                let token = stage.tokens.first().expect("parsed stages are non-empty");
                document.diagnostics.push(Diagnostic::error(
                    "SEM_UNKNOWN_COMMAND",
                    format!("unknown Bro command '{}'", stage.command),
                    token.range,
                    Some("Use a supported command such as find, list, create, copy, move, delete, or write."),
                ));
                continue;
            }
            if let Some(expression) = &stage.expression {
                validate_where_semantics(expression, &mut document.diagnostics);
            }
        }
        document.diagnostics.sort_by_key(|diagnostic| {
            (diagnostic.range.start, diagnostic.range.end, diagnostic.code.clone())
        });
        document
    }

    /// Return deterministic, context-sensitive completions at a byte offset.
    pub fn complete(&self, source: &str, offset: usize) -> Vec<CompletionItem> {
        const COMMANDS: &[(&str, &str)] = &[
            ("create", "Create a resource."),
            ("copy", "Copy resources."),
            ("move", "Move resources."),
            ("delete", "Delete or quarantine resources."),
            ("find", "Find resources."),
            ("list", "List resources."),
            ("write", "Write content to resources."),
            ("restore", "Restore a quarantined resource."),
            ("recover", "List or purge recovery resources."),
            ("where", "Filter resources with predicates."),
            ("take", "Keep the first N resources in a pipeline."),
            ("skip", "Skip the first N resources in a pipeline."),
            ("reverse", "Reverse pipeline result order."),
            ("sort", "Sort pipeline results."),
        ];
        const FIELDS: &[(&str, &str)] = &[
            ("type", "Match a provider-defined resource kind."),
            ("name", "Match the resource name attribute."),
            ("location", "Match the provider-owned opaque resource locator."),
            ("attribute.", "Match a provider-defined string attribute."),
            ("extension", "Match a filesystem extension when supplied by the provider."),
            ("size", "Compare size metadata when supplied by the provider."),
            ("modified", "Compare modification age when supplied by the provider."),
        ];
        const OPERATORS: &[(&str, &str)] = &[
            ("=", "Exact equality."),
            ("contains", "Substring match."),
            ("starts-with", "Prefix match."),
            ("ends-with", "Suffix match."),
            (">", "Greater than."),
            (">=", "Greater than or equal."),
            ("<", "Less than."),
            ("<=", "Less than or equal."),
        ];

        let mut cursor = offset.min(source.len());
        while !source.is_char_boundary(cursor) { cursor -= 1; }
        let lexed = lex(source);
        let active = lexed.tokens.iter().find(|token| {
            token.range.start <= cursor && cursor <= token.range.end
        });
        let replacement = active.map(|token| token.range).unwrap_or(TextRange::new(cursor, cursor));
        let prefix = active
            .filter(|token| token.kind == TokenKind::Word || token.kind == TokenKind::String)
            .map(|token| source[token.range.start..cursor.min(token.range.end)].to_owned())
            .unwrap_or_default();
        let previous = lexed.tokens.iter()
            .filter(|token| token.range.end <= cursor && !active.is_some_and(|current| std::ptr::eq(current, *token)))
            .collect::<Vec<_>>();
        let last = previous.last().map(|token| token.value.as_str());
        let mut stage_start = 0;
        for (index, token) in previous.iter().enumerate() {
            if is_word(token, "where") {
                stage_start = index;
            } else if is_word(token, "and")
                && previous.get(index + 1).is_some_and(|next| {
                    PIPELINE_COMMANDS.contains(&next.value.as_str())
                })
            {
                stage_start = index + 1;
            }
        }
        let stage_tokens = &previous[stage_start..];
        let stage_command = stage_tokens.first().map(|token| token.value.as_str()).unwrap_or_default();

        let mut candidates: Vec<(&str, &str, CompletionKind)> = Vec::new();
        if previous.is_empty() {
            candidates.extend(COMMANDS.iter().map(|(label, detail)| (*label, *detail, CompletionKind::Command)));
        } else if stage_command == "where" {
            let field = stage_tokens.get(1).map(|token| token.value.as_str());
            match last {
                Some("where") | Some("and") | Some("or") | Some("(") => {
                    candidates.extend(FIELDS.iter().map(|(label, detail)| (*label, *detail, CompletionKind::Field)));
                }
                Some("=") | Some("==") | Some("contains") | Some("starts-with") | Some("ends-with")
                | Some(">") | Some(">=") | Some("<") | Some("<=") => {
                    let values: &[(&str, &str)] = match field {
                        Some("type") => &[("file", "Filesystem file kind."), ("dir", "Directory kind.")],
                        Some("extension") => &[("rs", "Rust source extension."), ("ts", "TypeScript source extension.")],
                        Some("size") => &[("1kb", "Size threshold."), ("1mb", "Size threshold.")],
                        Some("modified") => &[("1d", "Age threshold."), ("7d", "Age threshold.")],
                        _ => &[],
                    };
                    candidates.extend(values.iter().map(|(label, detail)| (*label, *detail, CompletionKind::Value)));
                }
                _ if field.is_some_and(|value| FIELDS.iter().any(|(candidate, _)| *candidate == value)) => {
                    candidates.extend(OPERATORS.iter().map(|(label, detail)| (*label, *detail, CompletionKind::Operator)));
                }
                _ => {
                    candidates.extend(FIELDS.iter().map(|(label, detail)| (*label, *detail, CompletionKind::Field)));
                }
            }
        } else if last == Some("and") {
            candidates.extend(COMMANDS.iter()
                .filter(|(label, _)| PIPELINE_COMMANDS.contains(label))
                .map(|(label, detail)| (*label, *detail, CompletionKind::Command)));
        } else if stage_command != "where"
            && !previous.iter().any(|token| is_word(token, "where"))
            && stage_tokens.len() >= 2
        {
            candidates.push(("where", "Add a provider-neutral resource filter.", CompletionKind::Keyword));
            candidates.extend([
                ("--force", "Replace a compatible existing destination.", CompletionKind::Flag),
                ("--recursive", "Include directory contents recursively.", CompletionKind::Flag),
                ("--dry-run", "Show the planned operation without applying mutations.", CompletionKind::Flag),
                ("--json", "Emit machine-readable JSON.", CompletionKind::Flag),
            ]);
        } else if stage_command == "create" && stage_tokens.len() == 1 {
            candidates.extend([
                ("file", "Create a file.", CompletionKind::Value),
                ("dir", "Create a directory.", CompletionKind::Value),
            ]);
        } else if matches!(stage_command, "copy" | "move") && stage_tokens.len() == 1 {
            candidates.push(("to", "Set the destination for this pipeline stage.", CompletionKind::Keyword));
        } else {
            candidates.extend([
                ("--force", "Replace a compatible existing destination.", CompletionKind::Flag),
                ("--recursive", "Include directory contents recursively.", CompletionKind::Flag),
                ("--dry-run", "Show the planned operation without applying mutations.", CompletionKind::Flag),
                ("--json", "Emit machine-readable JSON.", CompletionKind::Flag),
            ]);
        }

        candidates.into_iter()
            .filter(|(label, _, _)| label.starts_with(&prefix))
            .map(|(label, detail, kind)| CompletionItem {
                label: label.to_owned(),
                insert_text: label.to_owned(),
                detail: detail.to_owned(),
                kind,
                replace_range: replacement,
            })
            .collect()
    }

    /// Complete using provider-supplied resource kinds and attribute values.
    ///
    /// The base completion engine remains provider-neutral. This optional
    /// context enriches suggestions for type and provider attribute predicates.
    pub fn complete_with_context(
        &self,
        source: &str,
        offset: usize,
        context: &CompletionContext,
    ) -> Vec<CompletionItem> {
        let mut items = self.complete(source, offset);
        let mut cursor = offset.min(source.len());
        while !source.is_char_boundary(cursor) { cursor -= 1; }
        let tokens = lex(source).tokens;
        let active = tokens.iter().find(|token| {
            token.range.start <= cursor && cursor <= token.range.end
        });
        let replacement = active.map(|token| token.range)
            .unwrap_or(TextRange::new(cursor, cursor));
        let prefix = active
            .filter(|token| matches!(token.kind, TokenKind::Word | TokenKind::String))
            .map(|token| source[token.range.start..cursor.min(token.range.end)].to_owned())
            .unwrap_or_default();
        let previous = tokens.iter()
            .filter(|token| token.range.end <= cursor && !active.is_some_and(|current| std::ptr::eq(current, *token)))
            .collect::<Vec<_>>();
        let last = previous.last().map(|token| token.value.as_str());
        let where_index = previous.iter().rposition(|token| is_word(token, "where"));
        let Some(where_index) = where_index else { return items; };
        let predicate_tokens = &previous[where_index + 1..];

        let mut suggestions = Vec::<(String, String, CompletionKind)>::new();
        if matches!(last, Some("where" | "and" | "or" | "(")) {
            suggestions.extend(context.attribute_names.iter().filter(|name| {
                !name.trim().is_empty() && !name.starts_with("attribute.")
            }).map(|name| (
                format!("attribute.{name}"),
                format!("Provider-supplied '{name}' resource attribute."),
                CompletionKind::Field,
            )));
        } else if matches!(
            last,
            Some("=" | "==" | "!=" | ">" | ">=" | "<" | "<=" | "contains" | "starts-with" | "ends-with")
        ) && predicate_tokens.len() >= 2 {
            let field = predicate_tokens[predicate_tokens.len() - 2].value.as_str();
            let values = if field == "type" {
                context.resource_kinds.iter().collect::<Vec<_>>()
            } else if let Some(name) = field.strip_prefix("attribute.") {
                context.attribute_values.get(name).into_iter().flatten().collect::<Vec<_>>()
            } else {
                Vec::new()
            };
            suggestions.extend(values.into_iter().map(|value| (
                value.clone(),
                format!("Provider-supplied value for '{field}'."),
                CompletionKind::Value,
            )));
        }

        for (label, detail, kind) in suggestions {
            if label.starts_with(&prefix) && !items.iter().any(|item| item.label == label) {
                items.push(CompletionItem {
                    label: label.clone(),
                    insert_text: label,
                    detail,
                    kind,
                    replace_range: replacement,
                });
            }
        }
        items.sort_by(|left, right| left.label.cmp(&right.label));
        items.dedup_by(|left, right| left.label == right.label);
        items
    }

    /// Return documentation for the token at or immediately before a byte offset.
    pub fn hover(&self, source: &str, offset: usize) -> Option<HoverInfo> {
        let mut cursor = offset.min(source.len());
        while !source.is_char_boundary(cursor) { cursor -= 1; }
        let tokens = lex(source).tokens;
        let token = tokens.iter().find(|token| {
            token.range.start <= cursor && cursor < token.range.end
        }).or_else(|| tokens.iter().rev().find(|token| token.range.end == cursor))?;
        let contents = match token.value.as_str() {
            "create" => "Create a resource. Use 'create file PATH' or 'create dir PATH'; shorthand resource inference is also supported.",
            "copy" => "Copy selected resources. Pipeline stages can use 'copy to DESTINATION'.",
            "move" => "Move selected resources. Pipeline stages can use 'move to DESTINATION'.",
            "delete" => "Delete selected resources. Normal deletion uses recoverable quarantine; permanent deletion must be explicit.",
            "find" => "Find resources matching a name, type, or content query.",
            "list" => "List resources from a provider.",
            "where" => "Filter resources with SQL-like predicates. AND binds more tightly than OR; parentheses group expressions.",
            "type" => "Match the provider-defined resource kind. Common filesystem kinds are file and directory.",
            "name" => "Match the resource name attribute when the provider supplies one.",
            "location" | "path" => "Match the resource's opaque provider-owned location. It is not necessarily a filesystem path.",
            "attribute." => "Match a provider-defined string attribute, for example attribute.status = active.",
            "extension" => "Match extension metadata when the provider supplies it; this is commonly filesystem-specific.",
            "size" => "Compare size metadata when the provider supplies it.",
            "modified" => "Compare modification age when the provider supplies it.",
            "contains" => "Substring comparison operator.",
            "starts-with" => "Prefix comparison operator.",
            "ends-with" => "Suffix comparison operator.",
            "take" => "Keep the first N resources in the current pipeline.",
            "skip" => "Skip the first N resources in the current pipeline.",
            "reverse" => "Reverse the current resource ordering.",
            "sort" => "Sort the current resources by a supported field.",
            "restore" => "Restore a resource from its Bro recovery path without overwriting an existing destination.",
            "recover" => "Inspect or explicitly purge quarantined resources.",
            _ => return None,
        };
        Some(HoverInfo { range: token.range, contents: contents.to_owned() })
    }
}

#[cfg(test)]
mod provider_completion_tests {
    use super::*;

    #[test]
    fn provider_context_completes_resource_kinds_and_attribute_names() {
        let service = LanguageService;
        let context = CompletionContext {
            resource_kinds: vec!["database_row".into(), "background_job".into()],
            attribute_names: vec!["status".into(), "owner".into()],
            attribute_values: Default::default(),
        };
        let source = "find resource . where type = data";
        let kinds = service.complete_with_context(source, source.len(), &context);
        assert!(kinds.iter().any(|item| item.label == "database_row"));
        let source = "find resource . where ";
        let fields = service.complete_with_context(source, source.len(), &context);
        assert!(fields.iter().any(|item| item.label == "attribute.status"));
        assert!(fields.iter().any(|item| item.label == "attribute.owner"));
    }

    #[test]
    fn provider_context_completes_attribute_values_without_changing_default_api() {
        let service = LanguageService;
        let context = CompletionContext {
            attribute_values: std::collections::BTreeMap::from([
                ("status".into(), vec!["queued".into(), "running".into()]),
            ]),
            ..CompletionContext::default()
        };
        let source = "find job . where attribute.status = run";
        let items = service.complete_with_context(source, source.len(), &context);
        assert!(items.iter().any(|item| item.label == "running"));
        assert!(service.complete(source, source.len()).iter().all(|item| item.label != "running"));
    }
}

#[cfg(test)]
mod semantic_analysis_tests {
    use super::*;

    #[test]
    fn analyze_reports_unknown_commands_with_source_ranges() {
        let source = "flind file src/";
        let document = LanguageService.analyze(source);
        let diagnostic = document.diagnostics.iter()
            .find(|diagnostic| diagnostic.code == "SEM_UNKNOWN_COMMAND")
            .unwrap();
        assert_eq!(&source[diagnostic.range.start..diagnostic.range.end], "flind");
        assert!(diagnostic.help.as_deref().unwrap().contains("find"));
    }

    #[test]
    fn analyze_validates_where_fields_operators_and_numeric_values() {
        let service = LanguageService;
        for (source, code) in [
            ("find file . where colour = blue", "SEM_UNKNOWN_WHERE_FIELD"),
            ("find file . where size contains large", "SEM_INVALID_WHERE_OPERATOR"),
            ("find file . where size > huge", "SEM_INVALID_SIZE_VALUE"),
            ("find file . where modified > tomorrow", "SEM_INVALID_AGE_VALUE"),
        ] {
            let document = service.analyze(source);
            assert!(document.diagnostics.iter().any(|diagnostic| diagnostic.code == code),
                "expected {code} for {source}: {:?}", document.diagnostics);
        }
    }

    #[test]
    fn analyze_accepts_provider_attributes_and_valid_numeric_units() {
        let document = LanguageService.analyze(
            "find job . where attribute.status = running and size >= 2MiB and modified > 7d",
        );
        assert!(document.diagnostics.is_empty(), "{:?}", document.diagnostics);
    }

    #[test]
    fn analyze_reports_empty_provider_attribute_key() {
        let document = LanguageService.analyze("find job . where attribute. = active");
        assert!(document.diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "SEM_EMPTY_ATTRIBUTE_KEY"
        }));
    }

    #[test]
    fn analyze_keeps_incomplete_editor_input_recoverable() {
        let document = LanguageService.analyze("find file . where size >");
        assert!(document.diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "PARSE_WHERE_EXPECTED_VALUE"
        }));
        assert!(!document.diagnostics.iter().any(|diagnostic| {
            diagnostic.code.starts_with("SEM_")
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lexer_tracks_utf8_byte_ranges_and_decodes_quoted_strings() {
        let source = "write file \"résumé\\nnotes\"";
        let result = lex(source);
        assert!(result.diagnostics.is_empty());
        let string = result.tokens.last().unwrap();
        assert_eq!(string.kind, TokenKind::String);
        assert_eq!(string.value, "résumé\nnotes");
        assert_eq!(&source[string.range.start..string.range.end], "\"résumé\\nnotes\"");
    }

    #[test]
    fn lexer_reports_unterminated_strings_without_panicking() {
        let result = lex("write file 'unfinished");
        assert_eq!(result.tokens.len(), 3);
        assert_eq!(result.diagnostics[0].code, "LEX_UNTERMINATED_STRING");
        assert_eq!(result.diagnostics[0].range.end, "write file 'unfinished".len());
    }

    #[test]
    fn lexer_keeps_inline_option_values_in_one_token() {
        let lexed = lex("--mode=fast -t=");
        assert_eq!(
            lexed.tokens.iter().map(|token| token.value.as_str()).collect::<Vec<_>>(),
            ["--mode=fast", "-t="],
        );
        assert!(lexed.diagnostics.is_empty());
    }

    #[test]
    fn lexer_recognizes_comparison_operators_and_parentheses() {
        let result = lex("where (size >= 10 and size != 20)");
        let kinds = result.tokens.iter().map(|token| token.kind).collect::<Vec<_>>();
        assert!(kinds.contains(&TokenKind::GreaterEqual));
        assert!(kinds.contains(&TokenKind::NotEqual));
        assert_eq!(kinds.iter().filter(|kind| **kind == TokenKind::LeftParen).count(), 1);
        assert_eq!(kinds.iter().filter(|kind| **kind == TokenKind::RightParen).count(), 1);
    }

    #[test]
    fn parser_splits_where_and_pipeline_stages_without_splitting_boolean_and() {
        let document = parse("find file src/ where type = file and extension = rs and take 10");
        assert_eq!(document.stages.len(), 3);
        assert_eq!(document.stages[0].command, "find");
        assert_eq!(document.stages[1].command, "where");
        assert_eq!(document.stages[2].command, "take");
        assert!(document.diagnostics.is_empty());
    }

    #[test]
    fn parser_reports_empty_and_trailing_pipeline_input() {
        let empty = parse("  ");
        assert_eq!(empty.diagnostics[0].code, "PARSE_EMPTY_DOCUMENT");
        let trailing = parse("find file src/ and");
        assert!(trailing.diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "PARSE_TRAILING_PIPELINE_SEPARATOR"
        }));
    }

    #[test]
    fn source_position_conversion_round_trips_utf8_and_clamps_invalid_positions() {
        let source = "first\nrépertoire\nlast";
        let offset = source.find("last").unwrap() + 2;
        let (line, column) = line_column(source, offset);
        assert_eq!((line, column), (2, 2));
        assert_eq!(offset_at_line_column(source, line, column), offset);
        let inside_character = source.find('é').unwrap() + 1;
        assert_eq!(offset_at_line_column(source, 1, 1), inside_character - 1);
        assert_eq!(offset_at_line_column(source, 99, 99), source.len());
        assert_eq!(offset_at_line_column(source, 0, 999), 5);
    }

    #[test]
    fn line_column_uses_utf8_byte_columns_and_safe_boundaries() {
        let source = "aé\nnext";
        assert_eq!(line_column(source, 3), (0, 3));
        assert_eq!(line_column(source, 4), (1, 0));
        assert_eq!(line_column(source, 2), (0, 1));
    }

    #[test]
    fn parser_recovers_after_a_malformed_stage() {
        let document = parse("(find file src/) and take 2");
        assert_eq!(document.stages.len(), 1);
        assert_eq!(document.stages[0].command, "take");
        assert_eq!(document.diagnostics[0].code, "PARSE_EXPECTED_COMMAND");
    }

    #[test]
    fn language_service_completes_where_fields_operators_and_values() {
        let service = LanguageService;
        let fields = service.complete("where ", 6);
        assert!(fields.iter().any(|item| item.label == "type" && item.kind == CompletionKind::Field));

        let operators = service.complete("where type ", 11);
        assert!(operators.iter().any(|item| item.label == "=" && item.kind == CompletionKind::Operator));

        let source = "where type = fi";
        let values = service.complete(source, source.len());
        let file = values.iter().find(|item| item.label == "file").unwrap();
        assert_eq!(file.replace_range, TextRange::new(13, 15));
    }

    #[test]
    fn language_service_completes_pipeline_stages_and_create_kinds() {
        let service = LanguageService;
        let pipeline = "find file src/ and ta";
        let items = service.complete(pipeline, pipeline.len());
        assert!(items.iter().any(|item| item.label == "take"));

        let create = "create ";
        let items = service.complete(create, create.len());
        assert!(items.iter().any(|item| item.label == "file"));
        assert!(items.iter().any(|item| item.label == "dir"));
    }

    #[test]
    fn language_service_suggests_where_after_a_resource_command() {
        let service = LanguageService;
        let source = "find file src/ wh";
        let items = service.complete(source, source.len());
        assert!(items.iter().any(|item| item.label == "where"));
    }

    #[test]
    fn where_ast_uses_sql_boolean_precedence() {
        let document = parse(
            "find file . where type = file or name contains README and extension = rs",
        );
        assert!(document.diagnostics.is_empty());
        let expression = document.stages[1].expression.as_ref().unwrap();
        match expression {
            WhereExpression::Or { right, .. } => {
                assert!(matches!(right.as_ref(), WhereExpression::And { .. }));
            }
            other => panic!("expected OR root with AND on the right, got {other:?}"),
        }
    }

    #[test]
    fn where_ast_preserves_parenthesized_groups_and_pipeline_boundaries() {
        let document = parse(
            "find file . where (type = file or name contains README) and extension = rs and take 5",
        );
        assert_eq!(document.stages.len(), 3);
        let expression = document.stages[1].expression.as_ref().unwrap();
        match expression {
            WhereExpression::And { left, .. } => {
                assert!(matches!(left.as_ref(), WhereExpression::Group { expression, .. }
                    if matches!(expression.as_ref(), WhereExpression::Or { .. })));
            }
            other => panic!("expected AND root with a grouped OR on the left, got {other:?}"),
        }
        assert_eq!(document.stages[2].command, "take");
    }

    #[test]
    fn where_parser_reports_missing_values_and_unclosed_groups() {
        let missing = parse("find file . where type =");
        assert!(missing.diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "PARSE_WHERE_EXPECTED_VALUE"
        }));
        let unclosed = parse("find file . where (type = file");
        assert!(unclosed.diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "PARSE_WHERE_UNCLOSED_GROUP"
        }));
    }

    #[test]
    fn where_ast_evaluates_provider_neutral_resource_attributes() -> anyhow::Result<()> {
        let resource = ResourceDescriptor::new(
            "jobs/critical/42",
            "background_job",
            Some("queue://critical/jobs/42"),
        )?
        .with_provider("queue")
        .with_attribute("status", "running")
        .with_attribute("owner", "platform-team")
        .with_attribute("name", "critical-job");

        let document = parse(
            "find job . where type = background_job and attribute.status = running and location contains critical",
        );
        assert!(document.diagnostics.is_empty());
        assert!(document.stages[1].expression.as_ref().unwrap().matches(&resource));

        let wrong_status = ResourceDescriptor::new(
            "jobs/critical/43",
            "background_job",
            Some("queue://critical/jobs/43"),
        )?
        .with_provider("queue")
        .with_attribute("status", "queued");
        assert!(!document.stages[1].expression.as_ref().unwrap().matches(&wrong_status));
        Ok(())
    }

    #[test]
    fn where_ast_evaluation_preserves_and_before_or_semantics() -> anyhow::Result<()> {
        let document = parse(
            "find file . where type = file or attribute.status = active and name contains report",
        );
        let expression = document.stages[1].expression.as_ref().unwrap();

        let file = ResourceDescriptor::new("src/main.rs", "file", Some("file:///src/main.rs"))?;
        assert!(expression.matches(&file));

        let active_report = ResourceDescriptor::new("job/1", "job", Some("queue://job/1"))?
            .with_attribute("status", "active")
            .with_attribute("name", "monthly-report");
        assert!(expression.matches(&active_report));

        let active_other = ResourceDescriptor::new("job/2", "job", Some("queue://job/2"))?
            .with_attribute("status", "active")
            .with_attribute("name", "deployment");
        assert!(!expression.matches(&active_other));
        Ok(())
    }

    #[test]
    fn where_ast_evaluates_provider_supplied_numeric_metadata() -> anyhow::Result<()> {
        let resource = ResourceDescriptor::new("artifact/1", "artifact", Some("store://artifact/1"))?
            .with_provider("object-store")
            .with_attribute("size_bytes", 2_048)
            .with_attribute("modified_age_seconds", 86_400);
        let document = parse("find artifact . where size >= 1KiB and modified > 7d");
        assert!(document.diagnostics.is_empty());
        assert!(document.stages[1].expression.as_ref().unwrap().matches(&resource));
        Ok(())
    }

    #[test]
    fn filesystem_metadata_predicates_do_not_match_when_provider_omits_metadata() -> anyhow::Result<()> {
        let resource = ResourceDescriptor::new("object/1", "remote_object", Some("remote://object/1"))?
            .with_provider("remote");
        let document = parse("find object . where extension = rs");
        assert!(!document.stages[1].expression.as_ref().unwrap().matches(&resource));
        Ok(())
    }

    #[test]
    fn language_service_hover_returns_documentation_and_source_range() {
        let service = LanguageService;
        let source = "find file src/";
        let hover = service.hover(source, 2).unwrap();
        assert_eq!(&source[hover.range.start..hover.range.end], "find");
        assert!(hover.contents.contains("Find resources"));
        assert!(service.hover(source, source.len()).is_none());
    }

    #[test]
    fn language_service_clamps_offsets_to_utf8_boundaries() {
        let service = LanguageService;
        let source = "where name contains résumé";
        let items = service.complete(source, 23);
        assert!(items.iter().all(|item| source.is_char_boundary(item.replace_range.start)));
        assert!(items.iter().all(|item| source.is_char_boundary(item.replace_range.end)));
    }
}


#[cfg(test)]
mod shared_where_token_tests {
    use super::*;

    #[test]
    fn shell_token_adapter_uses_the_same_precedence_and_grouping_rules() {
        let expression = parse_where_clause_tokens(&[
            "where".into(), "(".into(), "type".into(), "=".into(), "file".into(),
            "or".into(), "type".into(), "=".into(), "directory".into(), ")".into(),
            "and".into(), "extension".into(), "=".into(), "rs".into(),
        ]).unwrap();
        assert!(matches!(expression, WhereExpression::And { left, .. }
            if matches!(*left, WhereExpression::Group { .. })));
    }

    #[test]
    fn shell_token_adapter_accepts_legacy_equals_spelling() {
        let expression = parse_where_clause_tokens(&[
            "where".into(), "name".into(), "equals".into(), "main.rs".into(),
        ]).unwrap();
        assert!(matches!(expression, WhereExpression::Predicate(WherePredicate {
            operator, ..
        }) if operator == "="));
    }

    #[test]
    fn shell_token_adapter_returns_semantic_diagnostics_not_just_parse_errors() {
        let diagnostics = parse_where_clause_tokens(&[
            "where".into(), "unknown_field".into(), "=".into(), "value".into(),
        ]).unwrap_err();
        assert_eq!(diagnostics[0].code, "SEM_UNKNOWN_WHERE_FIELD");
    }

    #[test]
    fn shell_token_adapter_rejects_empty_values() {
        let diagnostics = parse_where_clause_tokens(&[
            "where".into(), "name".into(), "contains".into(), String::new(),
        ]).unwrap_err();
        assert_eq!(diagnostics[0].code, "SEM_EMPTY_WHERE_VALUE");
    }

    #[test]
    fn shell_token_adapter_rejects_malformed_predicates() {
        let diagnostics = parse_where_clause_tokens(&[
            "where".into(), "size".into(), ">".into(), "not-a-size".into(),
        ]).unwrap_err();
        assert_eq!(diagnostics[0].code, "SEM_INVALID_SIZE_VALUE");
    }
}
