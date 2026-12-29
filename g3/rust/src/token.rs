//! The text of a filter cut into tokens.

use std::fmt;

use crate::record::{split_while, take_quoted};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    /// The place of its first character in the filter, from 1.
    pub at: usize,
    pub kind: TokenKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TokenKind {
    Word(String),
    Quoted(String),
    Operator(Operator),
    And,
    Or,
    Not,
    Open,
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operator {
    Equal,
    NotEqual,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
    Contains,
}

/// Why a filter could not be cut into tokens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenMistake {
    UnexpectedCharacter,
    MalformedQuote,
}

/// Every operator as written. One that begins with another stands before it.
const OPERATORS: [(&str, Operator); 7] = [
    ("!=", Operator::NotEqual),
    ("<=", Operator::LessOrEqual),
    (">=", Operator::GreaterOrEqual),
    ("=", Operator::Equal),
    ("<", Operator::Less),
    (">", Operator::Greater),
    ("~", Operator::Contains),
];

impl fmt::Display for Operator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Equal => "=",
            Self::NotEqual => "!=",
            Self::Less => "<",
            Self::LessOrEqual => "<=",
            Self::Greater => ">",
            Self::GreaterOrEqual => ">=",
            Self::Contains => "~",
        })
    }
}

/// Cuts a filter into tokens. A mistake comes with its place, from 1.
pub fn tokenize(filter: &str) -> Result<Vec<Token>, (usize, TokenMistake)> {
    let mut tokens = Vec::new();
    let mut rest = filter.trim_start_matches(' ');
    while !rest.is_empty() {
        let at = filter.len() - rest.len() + 1;
        let (kind, after) = take_token(rest).map_err(|mistake| (at, mistake))?;
        tokens.push(Token { at, kind });
        rest = after.trim_start_matches(' ');
    }
    Ok(tokens)
}

fn take_token(text: &str) -> Result<(TokenKind, &str), TokenMistake> {
    if text.starts_with('"') {
        let (value, rest) = take_quoted(text).ok_or(TokenMistake::MalformedQuote)?;
        return Ok((TokenKind::Quoted(value), rest));
    }
    if let Some(rest) = text.strip_prefix('(') {
        return Ok((TokenKind::Open, rest));
    }
    if let Some(rest) = text.strip_prefix(')') {
        return Ok((TokenKind::Close, rest));
    }
    for (symbol, operator) in OPERATORS {
        if let Some(rest) = text.strip_prefix(symbol) {
            return Ok((TokenKind::Operator(operator), rest));
        }
    }
    let (word, rest) = split_while(text, |c| {
        c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')
    });
    let kind = match word {
        "" => return Err(TokenMistake::UnexpectedCharacter),
        "and" => TokenKind::And,
        "or" => TokenKind::Or,
        "not" => TokenKind::Not,
        _ => TokenKind::Word(word.to_owned()),
    };
    Ok((kind, rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spaces_are_needed_only_between_words() {
        let kinds = |text| -> Vec<TokenKind> {
            tokenize(text)
                .unwrap()
                .into_iter()
                .map(|token| token.kind)
                .collect()
        };
        assert_eq!(
            kinds("not(due>=5 or name~\"a b\")"),
            kinds(" not ( due >= 5 or name ~ \"a b\" ) ")
        );
        assert_eq!(kinds("And nota").len(), 2);
        assert_eq!(
            kinds("a<=!=b")[1..3],
            [Operator::LessOrEqual, Operator::NotEqual].map(TokenKind::Operator)
        );
    }

    #[test]
    fn mistakes_have_a_place() {
        assert_eq!(
            tokenize("due ! 5"),
            Err((5, TokenMistake::UnexpectedCharacter))
        );
        assert_eq!(tokenize("a\t"), Err((2, TokenMistake::UnexpectedCharacter)));
        assert_eq!(
            tokenize("name = \"a"),
            Err((8, TokenMistake::MalformedQuote))
        );
        assert_eq!(
            tokenize(r#"name = "\a""#),
            Err((8, TokenMistake::MalformedQuote))
        );
    }
}
