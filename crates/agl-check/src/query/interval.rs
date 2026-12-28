//! `agl query interval <place>` (DOC-SPEC 12, "What an interval diagnostic
//! shows", and the DOC-SPEC 14 query table; design 633, IX-6): what the
//! checker knows about the integer expression at a place, and why, with
//! no diagnostic to prompt it.

use crate::{PackageSource, Report};
use agl_syntax::diag::{self, Known, Related, range_words};
use agl_syntax::{SourceFile, Span};
use std::fmt;

/// What the type pass answers for `agl query interval`.
pub(crate) type Answer = Result<Found, Miss>;

/// What the type pass found at the place it was asked about.
pub(crate) struct Found {
    pub(crate) span: Span,
    pub(crate) known: Known,
    pub(crate) because: Vec<Related>,
}

/// Why the type pass found nothing at the place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Miss {
    /// The place is in no function body.
    OutsideBody,
    /// No expression of integer type contains it.
    NoInteger,
}

/// The answer to `agl query interval`: the expression at the place, the
/// interval known for it, and its causes.
#[derive(Debug)]
pub struct Interval {
    pub file: SourceFile,
    pub span: Span,
    pub known: Known,
    pub because: Vec<Related>,
}

/// Why `agl query interval` has no answer. Every variant but `Checked`
/// is a usage error.
#[derive(Debug)]
pub enum QueryError {
    /// The place is not `path:line:col`.
    BadPlace,
    /// No source file of the package has that path.
    NotInPackage,
    /// The file has no such line, or the line no such column.
    NoSuchPoint,
    /// The place is in no function body.
    OutsideBody,
    /// No expression of integer type contains the place.
    NoInteger,
    /// The package does not check: its report.
    Checked(Box<Report>),
}

impl fmt::Display for QueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            QueryError::BadPlace => "a place is written `path:line:col`",
            QueryError::NotInPackage => "no source file of the package has that path",
            QueryError::NoSuchPoint => "the file has no such line and column",
            QueryError::OutsideBody => "the place is in no function body",
            QueryError::NoInteger => "no expression of integer type contains the place",
            QueryError::Checked(_) => "the package does not check",
        })
    }
}

/// `place` read as `path:line:col`, line and column 1-based.
pub fn parse_place(place: &str) -> Result<(String, u32, u32), QueryError> {
    let mut parts = place.rsplitn(3, ':');
    let (Some(col), Some(line), Some(path)) = (parts.next(), parts.next(), parts.next()) else {
        return Err(QueryError::BadPlace);
    };
    match (line.parse::<u32>(), col.parse::<u32>()) {
        (Ok(l), Ok(c)) if l > 0 && c > 0 && !path.is_empty() => Ok((path.to_string(), l, c)),
        _ => Err(QueryError::BadPlace),
    }
}

/// The byte offset of 1-based `line` and `col` in `text`, the column
/// counted in Unicode scalars as diagnostics count it.
fn offset(text: &str, line: u32, col: u32) -> Option<u32> {
    let start = if line == 1 {
        0
    } else {
        let nth = usize::try_from(line).ok()?.checked_sub(2)?;
        text.match_indices('\n').nth(nth)?.0 + 1
    };
    let rest = text.get(start..)?;
    let line_text = rest.split('\n').next().unwrap_or_default();
    let (i, _) = line_text
        .char_indices()
        .nth(usize::try_from(col).ok()?.checked_sub(1)?)?;
    u32::try_from(start + i).ok()
}

/// What the checker knows about the smallest expression of integer type
/// inside a function body that holds `line:col` of file `path` of `src`.
/// Runs the whole check, canonical form included: a package with any
/// diagnostic, a format one too, gives its report and no answer.
pub fn interval(
    src: PackageSource,
    path: &str,
    line: u32,
    col: u32,
) -> Result<Interval, QueryError> {
    let bytes = src
        .files
        .iter()
        .find(|(p, _)| p == path)
        .map(|(_, b)| b)
        .ok_or(QueryError::NotInPackage)?;
    let at = std::str::from_utf8(bytes)
        .ok()
        .and_then(|t| offset(t, line, col))
        .ok_or(QueryError::NoSuchPoint)?;
    let crate::Ran {
        report,
        interval: found,
        ..
    } = crate::run_program(
        src,
        Default::default(),
        Vec::new(),
        crate::Want::Check,
        crate::Ask {
            interval_at: Some((path, at)),
            ..crate::Ask::default()
        },
        Some(Vec::new()),
        None,
    );
    if !report.is_clean() {
        return Err(QueryError::Checked(Box::new(report)));
    }
    let file = report
        .files
        .into_iter()
        .find(|f| f.file.name() == path)
        .map(|f| f.file)
        .ok_or(QueryError::NotInPackage)?;
    match found {
        Some(Ok(f)) => Ok(Interval {
            file,
            span: f.span,
            known: f.known,
            because: f.because,
        }),
        Some(Err(Miss::OutsideBody)) => Err(QueryError::OutsideBody),
        Some(Err(Miss::NoInteger)) | None => Err(QueryError::NoInteger),
    }
}

impl Interval {
    /// `path:range` and the expression on one line, then its `known` and
    /// `because` lines (IX-6).
    pub fn render(&self) -> String {
        let a = self.file.line_col(self.span.start);
        let b = self.file.line_col(self.span.end);
        let mut out = format!(
            "{}:{}:{}-{}:{} `{}`\n  known:    {}\n",
            self.file.name(),
            a.line,
            a.col,
            b.line,
            b.col,
            self.known.expr,
            range_words(self.known.range, &self.known.root)
        );
        diag::render_causes(&self.because, &mut out);
        out
    }

    /// One JSON object, as text: `span`, `expr`, `known` (one entry, as
    /// in a diagnostic) and `because`.
    pub fn to_json(&self) -> String {
        diag::interval_json(&self.file, self.span, &self.known, &self.because).to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_is_path_line_col() {
        assert_eq!(
            parse_place("src/a.agl:3:7").ok(),
            Some(("src/a.agl".to_string(), 3, 7))
        );
        for bad in ["main.agl", "src/a.agl:3", "a:0:1", "a:1:x", ":1:1"] {
            assert!(parse_place(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn columns_count_scalars() {
        let text = "ab\n\"éé\" + n\n";
        assert_eq!(offset(text, 1, 1), Some(0));
        assert_eq!(offset(text, 2, 1), Some(3));
        // `n` is the 8th scalar of line 2, after two 2-byte ones.
        assert_eq!(offset(text, 2, 8), Some(12));
        assert_eq!(offset(text, 2, 99), None);
        assert_eq!(offset(text, 9, 1), None);
    }
}
