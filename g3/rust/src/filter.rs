//! The text of a filter as a typed expression.
//!
//! ```text
//! filter  = both { "or" both }
//! both    = single { "and" single }
//! single  = "not" single | "(" filter ")" | field operator value
//! ```

use std::fmt;

use crate::fields::Value;
use crate::money::Money;
use crate::token::{Operator, Token, TokenKind, TokenMistake, tokenize};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Filter {
    /// True when any of them is.
    Any(Vec<Filter>),
    /// True when all of them are.
    All(Vec<Filter>),
    Not(Box<Filter>),
    Text {
        field: TextField,
        operator: TextOperator,
        value: String,
    },
    Exempt(bool),
    Lines {
        comparison: Comparison,
        value: i64,
    },
    Amount {
        field: AmountField,
        comparison: Comparison,
        value: Money,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextField {
    Account,
    Name,
    Region,
    Plan,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AmountField {
    Subtotal,
    Discount,
    Tax,
    Total,
    Credit,
    Due,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextOperator {
    Equal,
    NotEqual,
    Contains,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Comparison {
    Equal,
    NotEqual,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilterError {
    /// The place of the token at fault, from 1. The end is one past the last character.
    at: usize,
    mistake: FilterMistake,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum FilterMistake {
    Token(TokenMistake),
    ExpectedField,
    UnknownField(String),
    ExpectedOperator,
    WrongOperator { operator: Operator, field: String },
    ExpectedValue,
    BadValue(String),
    ExpectedClose,
    ExpectedEnd,
}

#[derive(Clone, Copy)]
enum Field {
    Text(TextField),
    Exempt,
    Lines,
    Amount(AmountField),
}

impl fmt::Display for FilterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "bad filter at {}: ", self.at)?;
        match &self.mistake {
            FilterMistake::Token(TokenMistake::UnexpectedCharacter) => {
                f.write_str("unexpected character")
            }
            FilterMistake::Token(TokenMistake::MalformedQuote) => f.write_str("malformed quote"),
            FilterMistake::ExpectedField => f.write_str("expected a field"),
            FilterMistake::UnknownField(word) => write!(f, "unknown field {word}"),
            FilterMistake::ExpectedOperator => f.write_str("expected an operator"),
            FilterMistake::WrongOperator { operator, field } => {
                write!(f, "{operator} does not go with {field}")
            }
            FilterMistake::ExpectedValue => f.write_str("expected a value"),
            FilterMistake::BadValue(value) => write!(f, "bad value \"{value}\""),
            FilterMistake::ExpectedClose => f.write_str("expected )"),
            FilterMistake::ExpectedEnd => f.write_str("expected and, or or the end"),
        }
    }
}

impl std::error::Error for FilterError {}

impl Field {
    fn parse(word: &str) -> Option<Self> {
        Some(match word {
            "account" => Self::Text(TextField::Account),
            "name" => Self::Text(TextField::Name),
            "region" => Self::Text(TextField::Region),
            "plan" => Self::Text(TextField::Plan),
            "exempt" => Self::Exempt,
            "lines" => Self::Lines,
            "subtotal" => Self::Amount(AmountField::Subtotal),
            "discount" => Self::Amount(AmountField::Discount),
            "tax" => Self::Amount(AmountField::Tax),
            "total" => Self::Amount(AmountField::Total),
            "credit" => Self::Amount(AmountField::Credit),
            "due" => Self::Amount(AmountField::Due),
            _ => return None,
        })
    }
}

impl TextOperator {
    fn of(operator: Operator) -> Option<Self> {
        match operator {
            Operator::Equal => Some(Self::Equal),
            Operator::NotEqual => Some(Self::NotEqual),
            Operator::Contains => Some(Self::Contains),
            Operator::Less
            | Operator::LessOrEqual
            | Operator::Greater
            | Operator::GreaterOrEqual => None,
        }
    }
}

impl Comparison {
    fn of(operator: Operator) -> Option<Self> {
        match operator {
            Operator::Equal => Some(Self::Equal),
            Operator::NotEqual => Some(Self::NotEqual),
            Operator::Less => Some(Self::Less),
            Operator::LessOrEqual => Some(Self::LessOrEqual),
            Operator::Greater => Some(Self::Greater),
            Operator::GreaterOrEqual => Some(Self::GreaterOrEqual),
            Operator::Contains => None,
        }
    }

    pub fn holds<T: Ord>(self, left: &T, right: &T) -> bool {
        match self {
            Self::Equal => left == right,
            Self::NotEqual => left != right,
            Self::Less => left < right,
            Self::LessOrEqual => left <= right,
            Self::Greater => left > right,
            Self::GreaterOrEqual => left >= right,
        }
    }
}

impl Filter {
    pub fn parse(text: &str) -> Result<Self, FilterError> {
        let tokens = tokenize(text).map_err(|(at, mistake)| FilterError {
            at,
            mistake: FilterMistake::Token(mistake),
        })?;
        let mut parser = Parser {
            rest: &tokens,
            end: text.len() + 1,
        };
        let filter = parser.filter()?;
        if parser.rest.is_empty() {
            Ok(filter)
        } else {
            Err(parser.expected(FilterMistake::ExpectedEnd))
        }
    }
}

struct Parser<'t> {
    rest: &'t [Token],
    /// The place that the end of the filter counts as.
    end: usize,
}

impl<'t> Parser<'t> {
    fn filter(&mut self) -> Result<Filter, FilterError> {
        let mut any = vec![self.both()?];
        while self.take(&TokenKind::Or) {
            any.push(self.both()?);
        }
        Ok(Filter::Any(any))
    }

    fn both(&mut self) -> Result<Filter, FilterError> {
        let mut all = vec![self.single()?];
        while self.take(&TokenKind::And) {
            all.push(self.single()?);
        }
        Ok(Filter::All(all))
    }

    fn single(&mut self) -> Result<Filter, FilterError> {
        if self.take(&TokenKind::Not) {
            return Ok(Filter::Not(Box::new(self.single()?)));
        }
        if self.take(&TokenKind::Open) {
            let filter = self.filter()?;
            if !self.take(&TokenKind::Close) {
                return Err(self.expected(FilterMistake::ExpectedClose));
            }
            return Ok(filter);
        }
        self.test()
    }

    /// Reads `field operator value`.
    fn test(&mut self) -> Result<Filter, FilterError> {
        let at = self.at();
        let Some(TokenKind::Word(name)) = self.peek() else {
            return Err(self.expected(FilterMistake::ExpectedField));
        };
        let field = Field::parse(name).ok_or_else(|| FilterError {
            at,
            mistake: FilterMistake::UnknownField(name.clone()),
        })?;
        self.advance();

        let at = self.at();
        let Some(&TokenKind::Operator(operator)) = self.peek() else {
            return Err(self.expected(FilterMistake::ExpectedOperator));
        };
        self.advance();
        let wrong_operator = || {
            let mistake = FilterMistake::WrongOperator {
                operator,
                field: name.clone(),
            };
            FilterError { at, mistake }
        };

        match field {
            Field::Text(field) => {
                let operator = TextOperator::of(operator).ok_or_else(wrong_operator)?;
                let value = self.value(|text| Some(text.to_owned()))?;
                Ok(Filter::Text {
                    field,
                    operator,
                    value,
                })
            }
            Field::Exempt => {
                let equal = match operator {
                    Operator::Equal => true,
                    Operator::NotEqual => false,
                    _ => return Err(wrong_operator()),
                };
                let value = self.value(bool::parse)?;
                Ok(Filter::Exempt(value == equal))
            }
            Field::Lines => {
                let comparison = Comparison::of(operator).ok_or_else(wrong_operator)?;
                let value = self.value(<i64 as Value>::parse)?;
                Ok(Filter::Lines { comparison, value })
            }
            Field::Amount(field) => {
                let comparison = Comparison::of(operator).ok_or_else(wrong_operator)?;
                let value = self.value(parse_amount)?;
                Ok(Filter::Amount {
                    field,
                    comparison,
                    value,
                })
            }
        }
    }

    fn value<T>(&mut self, parse: impl FnOnce(&str) -> Option<T>) -> Result<T, FilterError> {
        let at = self.at();
        let Some(TokenKind::Word(text) | TokenKind::Quoted(text)) = self.peek() else {
            return Err(self.expected(FilterMistake::ExpectedValue));
        };
        self.advance();
        let mistake = || FilterError {
            at,
            mistake: FilterMistake::BadValue(text.clone()),
        };
        parse(text).ok_or_else(mistake)
    }

    fn peek(&self) -> Option<&'t TokenKind> {
        self.rest.first().map(|token| &token.kind)
    }

    fn at(&self) -> usize {
        self.rest.first().map_or(self.end, |token| token.at)
    }

    fn advance(&mut self) {
        self.rest = self.rest.get(1..).unwrap_or_default();
    }

    /// Takes the next token if it is `kind`.
    fn take(&mut self, kind: &TokenKind) -> bool {
        let found = self.peek() == Some(kind);
        if found {
            self.advance();
        }
        found
    }

    /// The error that the next token is not what must stand there.
    fn expected(&self, mistake: FilterMistake) -> FilterError {
        FilterError {
            at: self.at(),
            mistake,
        }
    }
}

/// Reads an amount, or a count of whole units: `100` is `100.00`.
fn parse_amount(text: &str) -> Option<Money> {
    let whole = || <i64 as Value>::parse(text).map(|units| Money::from_cents(units * 100));
    Money::parse(text).or_else(whole)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::money;

    fn mistake(text: &str) -> String {
        Filter::parse(text).unwrap_err().to_string()
    }

    fn lines(value: i64) -> Filter {
        Filter::Lines {
            comparison: Comparison::Equal,
            value,
        }
    }

    #[test]
    fn and_binds_closer_than_or() {
        let filter = Filter::parse("lines=1 or lines=2 and not lines=3").unwrap();
        let expected = Filter::Any(vec![
            Filter::All(vec![lines(1)]),
            Filter::All(vec![lines(2), Filter::Not(Box::new(lines(3)))]),
        ]);
        assert_eq!(filter, expected);
        assert_ne!(
            Filter::parse("(lines=1 or lines=2) and not lines=3").unwrap(),
            expected
        );
    }

    #[test]
    fn values_have_the_type_of_their_field() {
        let single = |filter| Filter::Any(vec![Filter::All(vec![filter])]);
        let due = |value| {
            let comparison = Comparison::Greater;
            single(Filter::Amount {
                field: AmountField::Due,
                comparison,
                value,
            })
        };
        assert_eq!(Filter::parse("due > 100"), Ok(due(money("100.00"))));
        assert_eq!(Filter::parse("due > \"5.25\""), Ok(due(money("5.25"))));
        assert_eq!(
            Filter::parse("exempt != yes"),
            Ok(single(Filter::Exempt(false)))
        );
    }

    #[test]
    fn mistakes_name_the_first_token_at_fault() {
        for (text, expected) in [
            ("", "1: expected a field"),
            ("due = 5 and  ", "14: expected a field"),
            ("and", "1: expected a field"),
            ("\"due\" = 5", "1: expected a field"),
            ("owed ? 5", "6: unexpected character"),
            ("owed", "1: unknown field owed"),
            ("due", "4: expected an operator"),
            ("due 5", "5: expected an operator"),
            ("due ~", "5: ~ does not go with due"),
            ("exempt < yes", "8: < does not go with exempt"),
            ("name >= a", "6: >= does not go with name"),
            ("due = or", "7: expected a value"),
            ("due = 5.0", "7: bad value \"5.0\""),
            ("lines = 1.00", "9: bad value \"1.00\""),
            ("(due = 5", "9: expected )"),
            ("(due = 5 due", "10: expected )"),
            ("due = 5)", "8: expected and, or or the end"),
            ("due = 5 not", "9: expected and, or or the end"),
        ] {
            assert_eq!(
                mistake(text),
                format!("bad filter at {expected}"),
                "{text:?}"
            );
        }
    }
}
