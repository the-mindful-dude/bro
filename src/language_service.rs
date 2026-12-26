//! Source-text front end for editor and embedded consumers.
//!
//! The CLI may tokenize shell arguments before calling its compatibility
//! parser. Editor clients should use this module directly: offsets are UTF-8
//! byte offsets, tokens retain source ranges, and incomplete input is reported
//! as diagnostics rather than treated as a process-level failure.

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
    fn error(code: &str, message: impl Into<String>, range: TextRange, help: Option<&str>) -> Self {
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

        while cursor < bytes.len() {
            let current = source[cursor..].chars().next().expect("cursor is a character boundary");
            if current.is_whitespace() || matches!(current, '(' | ')' | '=' | '>' | '<' | '!' | '"' | '\'') {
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
}

/// Parsed source document with recoverable diagnostics.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Document {
    pub stages: Vec<PipelineStage>,
    pub diagnostics: Vec<Diagnostic>,
}

const PIPELINE_COMMANDS: &[&str] = &[
    "copy", "move", "delete", "create", "write", "where", "take", "skip", "reverse", "sort",
];

fn is_word(token: &Token, expected: &str) -> bool {
    token.kind == TokenKind::Word && token.value == expected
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
    for (index, token) in lexed.tokens.iter().enumerate() {
        let previous_group_has_tokens = groups.last().is_some_and(|group| !group.is_empty());
        let next_is_stage = lexed.tokens.get(index + 1).is_some_and(|next| {
            next.kind == TokenKind::Word && PIPELINE_COMMANDS.contains(&next.value.as_str())
        });
        let starts_where = is_word(token, "where") && groups.len() == 1 && previous_group_has_tokens;
        let starts_pipeline_stage = is_word(token, "and") && next_is_stage && previous_group_has_tokens;

        if starts_where || starts_pipeline_stage {
            groups.push(Vec::new());
        } else {
            groups.last_mut().expect("initial group exists").push(token.clone());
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
        stages.push(PipelineStage {
            command: first.value.clone(),
            tokens: group,
            range,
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
    fn line_column_uses_utf8_byte_columns_and_safe_boundaries() {
        let source = "aé\nnext";
        assert_eq!(line_column(source, 3), (0, 3));
        assert_eq!(line_column(source, 4), (1, 0));
        assert_eq!(line_column(source, 2), (0, 1));
    }

    #[test]
    fn parser_recovers_after_a_malformed_stage() {
        let document = parse("(find file src/) and take 2");
        assert_eq!(document.stages.len(), 2);
        assert_eq!(document.stages[1].command, "take");
        assert_eq!(document.diagnostics[0].code, "PARSE_EXPECTED_COMMAND");
    }
}
