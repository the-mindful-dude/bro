//! Serializable, source-preserving syntax tree built from the language parser.
//!
//! The AST intentionally describes syntax rather than filesystem operations.
//! Command-specific meaning belongs to semantic analysis and language-owned
//! command schemas, not to the CLI argument parser.

use crate::{
    parse, Diagnostic, Document, TextRange, Token, TokenKind, WhereExpression,
};
use serde::{Deserialize, Serialize};

/// A complete source document represented as command stages and arguments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AstDocument {
    /// Original source is retained so consumers can reproduce exact syntax
    /// and use ranges without reconstructing quoting or whitespace.
    pub source: String,
    pub stages: Vec<AstStage>,
    pub diagnostics: Vec<Diagnostic>,
}

/// One command or language pipeline stage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AstStage {
    pub command: String,
    pub command_range: TextRange,
    pub arguments: Vec<AstArgument>,
    /// Present for a standalone `where` stage.
    pub expression: Option<WhereExpression>,
    pub range: TextRange,
}

/// Syntax-level command argument. No filesystem or provider assumptions are
/// made about positional values or option names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AstArgument {
    Positional {
        value: AstValue,
    },
    Option {
        /// Option spelling without its leading dash(es).
        name: String,
        /// Original spelling, including leading dash(es).
        spelling: String,
        /// A value supplied using `--name=value` or `-n=value`.
        inline_value: Option<AstValue>,
        range: TextRange,
    },
    /// The `--` marker terminates option recognition for this stage.
    EndOfOptions {
        range: TextRange,
    },
}

/// A literal token with its lexical category and exact source range.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AstValue {
    pub value: String,
    pub token_kind: TokenKind,
    pub range: TextRange,
}

impl AstValue {
    fn from_token(token: &Token) -> Self {
        Self {
            value: token.value.clone(),
            token_kind: token.kind,
            range: token.range,
        }
    }
}

/// Convert the existing grammar document into a stable, serializable AST.
///
/// This pass does not infer option arity. An option's value is represented
/// inline only when the source explicitly uses an equals sign. This avoids
/// incorrectly treating a following positional argument as an option value
/// before command-specific schemas are available.
pub fn build_ast(source: &str, document: Document) -> AstDocument {
    let mut stages = Vec::with_capacity(document.stages.len());
    for stage in document.stages {
        let command_token = stage.tokens.first();
        let command_range = command_token.map(|token| token.range).unwrap_or_default();
        let mut arguments = Vec::new();
        let mut options_enabled = true;

        for token in stage.tokens.iter().skip(1) {
            if options_enabled && token.kind == TokenKind::Word && token.value == "--" {
                options_enabled = false;
                arguments.push(AstArgument::EndOfOptions { range: token.range });
                continue;
            }

            if options_enabled && token.kind == TokenKind::Word {
                if let Some((name, value)) = split_option(&token.value) {
                    let inline_value = value.map(|value| AstValue {
                        value: value.to_owned(),
                        token_kind: TokenKind::Word,
                        range: TextRange::new(
                            token.range.start + token.value.find('=').unwrap_or(token.value.len()) + 1,
                            token.range.end,
                        ),
                    });
                    arguments.push(AstArgument::Option {
                        name: name.to_owned(),
                        spelling: token.value.clone(),
                        inline_value,
                        range: token.range,
                    });
                    continue;
                }
            }

            arguments.push(AstArgument::Positional {
                value: AstValue::from_token(token),
            });
        }

        stages.push(AstStage {
            command: stage.command,
            command_range,
            arguments,
            expression: stage.expression,
            range: stage.range,
        });
    }

    AstDocument {
        source: source.to_owned(),
        stages,
        diagnostics: document.diagnostics,
    }
}

fn split_option(value: &str) -> Option<(&str, Option<&str>)> {
    let stripped = value.strip_prefix("--")
        .or_else(|| {
            let short = value.strip_prefix('-')?;
            (!short.is_empty() && short.as_bytes()[0].is_ascii_alphabetic()).then_some(short)
        })?;
    if stripped.is_empty() {
        return None;
    }
    let (name, value) = match stripped.split_once('=') {
        Some((name, value)) if !name.is_empty() => (name, Some(value)),
        Some(_) => return None,
        None => (stripped, None),
    };
    Some((name, value))
}

/// Parse and build the source-preserving AST in one operation.
pub fn parse_ast(source: &str) -> AstDocument {
    build_ast(source, parse(source))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{lex, LexResult};

    #[test]
    fn ast_preserves_original_source_and_utf8_ranges() {
        let source = r#"copy "café file.txt" destination/ --mode=fast"#;
        let ast = parse_ast(source);
        assert_eq!(ast.source, source);
        let stage = &ast.stages[0];
        assert_eq!(&source[stage.command_range.start..stage.command_range.end], "copy");
        let AstArgument::Positional { value } = &stage.arguments[0] else {
            panic!("quoted path should remain positional");
        };
        assert_eq!(value.value, "café file.txt");
        assert_eq!(&source[value.range.start..value.range.end], r#""café file.txt""#);
        let AstArgument::Option { name, inline_value, .. } = &stage.arguments[2] else {
            panic!("expected inline option");
        };
        assert_eq!(name, "mode");
        assert_eq!(inline_value.as_ref().unwrap().value, "fast");
    }

    #[test]
    fn option_terminator_preserves_later_dash_prefixed_values() {
        let ast = parse_ast("write file.txt -- --literal -value");
        let arguments = &ast.stages[0].arguments;
        assert!(matches!(arguments[1], AstArgument::EndOfOptions { .. }));
        assert!(matches!(&arguments[2], AstArgument::Positional { value } if value.value == "--literal"));
        assert!(matches!(&arguments[3], AstArgument::Positional { value } if value.value == "-value"));
    }

    #[test]
    fn short_options_and_empty_inline_values_are_preserved() {
        let ast = parse_ast("copy source/ target/ -t= --force");
        let arguments = &ast.stages[0].arguments;
        assert!(matches!(&arguments[2], AstArgument::Option { name, inline_value: Some(value), .. } if name == "t" && value.value.is_empty()));
        assert!(matches!(&arguments[3], AstArgument::Option { name, inline_value: None, .. } if name == "force"));
    }

    #[test]
    fn lexical_diagnostics_survive_ast_construction() {
        let ast = parse_ast(r#"write file.txt "unfinished"#);
        assert!(ast.diagnostics.iter().any(|diagnostic| diagnostic.code == "LEX_UNTERMINATED_STRING"));
    }

    #[test]
    fn existing_where_expression_is_preserved_in_ast() {
        let ast = parse_ast("find file . where type = file and size > 1KiB");
        assert!(ast.stages.iter().any(|stage| stage.expression.is_some()));
    }

    #[test]
    fn lexer_ranges_are_compatible_with_ast_source_ranges() {
        let source = "copy src/ dst/";
        let lexed: LexResult = lex(source);
        let ast = parse_ast(source);
        assert_eq!(lexed.tokens[0].range, ast.stages[0].command_range);
        assert_eq!(ast.stages[0].arguments.len(), 2);
    }
}
