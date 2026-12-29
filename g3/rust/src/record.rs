//! The record format that all input files share: a kind and then `name=value` fields.

use std::borrow::Cow;

use crate::problem::{InputFile, Mistake, Problem};

/// One line of input, split into its parts. No field name is there twice.
#[derive(Debug, PartialEq, Eq)]
pub struct Record<'a> {
    pub kind: &'a str,
    pub fields: Vec<Field<'a>>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Field<'a> {
    pub name: &'a str,
    /// The value without its quotes and escapes.
    pub value: Cow<'a, str>,
}

/// A value and the line it was read from.
#[derive(Debug, PartialEq, Eq)]
pub struct Located<T> {
    pub line: usize,
    pub value: T,
}

/// A file after stage 1 of loading: the records that are right and the problems of the others.
#[derive(Debug)]
pub struct ParsedFile<T> {
    pub file: InputFile,
    pub records: Vec<Located<T>>,
    pub problems: Vec<Problem>,
}

impl<'a> Record<'a> {
    pub fn value(&self, name: &str) -> Option<&str> {
        self.fields
            .iter()
            .find(|field| field.name == name)
            .map(|field| field.value.as_ref())
    }

    /// Splits a line. One that holds no record, such as a comment, gives `None`.
    fn parse(line: &'a str) -> Result<Option<Self>, Mistake> {
        let text = skip_spaces(line);
        if text.is_empty() || text.starts_with('#') {
            return Ok(None);
        }
        let (kind, mut rest) = split_while(text, |c| c.is_ascii_lowercase());
        if kind.is_empty() || !at_boundary(rest) {
            return Err(Mistake::ExpectedKind);
        }
        let mut fields: Vec<Field<'a>> = Vec::new();
        loop {
            rest = skip_spaces(rest);
            if rest.is_empty() {
                break;
            }
            let column = line.len() - rest.len() + 1;
            let (field, after) = take_field(rest).ok_or(Mistake::MalformedField { column })?;
            fields.push(field);
            rest = after;
        }
        let twice = fields.iter().enumerate().find(|(at, field)| {
            fields[..*at]
                .iter()
                .any(|earlier| earlier.name == field.name)
        });
        match twice {
            Some((_, field)) => Err(Mistake::FieldTwice {
                name: field.name.to_owned(),
            }),
            None => Ok(Some(Self { kind, fields })),
        }
    }
}

/// Reads every record of a file with `read`, which checks one record on its own.
pub fn parse_file<T>(
    file: InputFile,
    text: &str,
    read: impl Fn(&Record) -> Result<T, Mistake>,
) -> ParsedFile<T> {
    let mut parsed = ParsedFile {
        file,
        records: Vec::new(),
        problems: Vec::new(),
    };
    // Not `lines()`, which would take a carriage return off the end.
    for (line, text) in (1..).zip(text.split('\n')) {
        let value = match Record::parse(text) {
            Ok(None) => continue,
            Ok(Some(record)) => read(&record),
            Err(mistake) => Err(mistake),
        };
        match value {
            Ok(value) => parsed.records.push(Located { line, value }),
            Err(mistake) => {
                parsed.problems.push(Problem {
                    file: parsed.file.clone(),
                    line,
                    mistake,
                });
            }
        }
    }
    parsed
}

/// Takes a quoted value off the start of `text`, and gives it unescaped with what follows it.
/// `None` when it has no end or escapes anything but a quote or a backslash.
pub fn take_quoted(text: &str) -> Option<(String, &str)> {
    let body = text.strip_prefix('"')?;
    let mut value = String::new();
    let mut chars = body.chars();
    loop {
        match chars.next()? {
            '"' => return Some((value, chars.as_str())),
            '\\' => value.push(chars.next().filter(|c| matches!(c, '"' | '\\'))?),
            c => value.push(c),
        }
    }
}

/// Splits `text` before the first character that `belongs` is false for.
pub fn split_while(text: &str, belongs: impl Fn(char) -> bool) -> (&str, &str) {
    text.split_at(text.find(|c| !belongs(c)).unwrap_or(text.len()))
}

fn take_field(text: &str) -> Option<(Field<'_>, &str)> {
    let (name, rest) = split_while(text, |c| c.is_ascii_lowercase() || c == '_');
    let rest = rest.strip_prefix('=')?;
    let (value, rest) = if rest.starts_with('"') {
        let (value, rest) = take_quoted(rest)?;
        (Cow::Owned(value), rest)
    } else {
        let (value, rest) = split_while(rest, |c| c != ' ' && c != '"');
        if value.is_empty() {
            return None;
        }
        (Cow::Borrowed(value), rest)
    };
    (!name.is_empty() && at_boundary(rest)).then_some((Field { name, value }, rest))
}

fn skip_spaces(text: &str) -> &str {
    text.trim_start_matches(' ')
}

fn at_boundary(rest: &str) -> bool {
    rest.is_empty() || rest.starts_with(' ')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(line: &str) -> Vec<(String, String)> {
        let record = Record::parse(line).unwrap().unwrap();
        record
            .fields
            .iter()
            .map(|f| (f.name.to_owned(), f.value.to_string()))
            .collect()
    }

    #[test]
    fn lines_without_a_record_are_skipped() {
        for line in ["", "   ", "# note", "  # note"] {
            assert_eq!(Record::parse(line), Ok(None), "{line:?}");
        }
    }

    #[test]
    fn quoting_is_only_spelling() {
        let expected = vec![
            ("id".to_owned(), "a".to_owned()),
            ("x".to_owned(), "1.0".to_owned()),
        ];
        assert_eq!(fields("k id=a x=1.0"), expected);
        assert_eq!(fields("  k   id=\"a\"  x=\"1.0\" "), expected);
        assert_eq!(fields(r#"k n="a \"b\" \\" m="""#)[0].1, r#"a "b" \"#);
    }

    #[test]
    fn a_line_starts_with_a_kind() {
        for line in ["Meter id=a", "=x", "k\tid=a", "\t", "k=1"] {
            assert_eq!(Record::parse(line), Err(Mistake::ExpectedKind), "{line:?}");
        }
    }

    #[test]
    fn malformed_fields_are_placed_at_their_first_character() {
        for (line, column) in [
            ("k id=", 3),
            ("k id =a", 3),
            ("k  a=1 id", 8),
            ("k a=x\"y", 3),
            ("k a=\"x\"b=1", 3),
            ("k a=\"x", 3),
            (r#"k a="\n""#, 3),
            ("k A=1", 3),
        ] {
            assert_eq!(
                Record::parse(line),
                Err(Mistake::MalformedField { column }),
                "{line:?}"
            );
        }
    }

    #[test]
    fn a_malformed_field_comes_before_a_repeated_one() {
        let twice = Mistake::FieldTwice {
            name: "a".to_owned(),
        };
        assert_eq!(Record::parse("k a=1 b=1 a=2 b=2"), Err(twice));
        assert_eq!(
            Record::parse("k a=1 a=2 b"),
            Err(Mistake::MalformedField { column: 11 })
        );
    }

    #[test]
    fn skipped_lines_are_counted() {
        let parsed = parse_file(InputFile::Catalog, "# one\n\nk a=1\n?\nk", |r| {
            Ok(r.fields.len())
        });
        assert_eq!(
            parsed.records,
            [Located { line: 3, value: 1 }, Located { line: 5, value: 0 }]
        );
        assert_eq!(parsed.problems.len(), 1);
        assert_eq!(parsed.problems[0].line, 4);
    }
}
