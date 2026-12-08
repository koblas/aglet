//! `agl check`'s formatting check: E0010 with a safe fix (design 003, F-15).

use super::{FmtError, format_parsed, has_errors};
use crate::diag::{self, Applicability, Diagnostic, Edit};
use crate::span::Span;
use crate::{Root, parse_root};

/// Parses `src` as a file once. Returns the parse diagnostics; when there
/// are no errors and the formatted output differs, adds one E0010 whose safe
/// fix turns `src` into the formatted output. `Err` is the message of a
/// failed self-check: a formatter bug, never a property of the input.
pub fn check_file(src: &str) -> Result<Vec<Diagnostic>, String> {
    let parsed = parse_root(src, Root::File);
    if has_errors(&parsed) {
        return Ok(parsed.diagnostics);
    }
    let out = match format_parsed(src, &parsed, Root::File) {
        Ok(out) => out,
        Err(FmtError::Internal(m)) => return Err(m),
        // Not reached: the parse has no errors.
        Err(FmtError::Syntax(_)) => return Ok(parsed.diagnostics),
    };
    let mut diags = parsed.diagnostics;
    if let Some(edit) = minimal_edit(src, &out) {
        let start = edit.span.start as usize;
        let end = src
            .get(start..)
            .and_then(|rest| rest.find('\n'))
            .map_or(src.len(), |i| start + i);
        let d = Diagnostic::error(
            "format-file-not-canonical",
            Span::new(start, end),
            "not in canonical form; `agl fmt` rewrites the file",
        )
        .with_fix("format the file", Applicability::Safe, vec![edit]);
        diags.push(d);
        diag::sort(&mut diags);
    }
    Ok(diags)
}

/// The one edit that turns `a` into `b`, over the smallest differing region,
/// or `None` when they are equal. The common prefix and suffix are computed
/// on bytes, snapped to char boundaries, and the suffix is clamped so the two
/// never overlap.
pub(crate) fn minimal_edit(a: &str, b: &str) -> Option<Edit> {
    if a == b {
        return None;
    }
    let (ab, bb) = (a.as_bytes(), b.as_bytes());
    let mut p = ab.iter().zip(bb).take_while(|(x, y)| x == y).count();
    while p > 0 && !(a.is_char_boundary(p) && b.is_char_boundary(p)) {
        p -= 1;
    }
    let max = ab.len().min(bb.len()) - p;
    let mut s = ab
        .iter()
        .rev()
        .zip(bb.iter().rev())
        .take_while(|(x, y)| x == y)
        .count()
        .min(max);
    while s > 0 && !(a.is_char_boundary(ab.len() - s) && b.is_char_boundary(bb.len() - s)) {
        s -= 1;
    }
    let replace = b.get(p..bb.len() - s)?.to_string();
    Some(Edit {
        span: Span::new(p, ab.len() - s),
        replace,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diag::apply_edits;

    fn roundtrip(a: &str, b: &str) -> Edit {
        let e = minimal_edit(a, b).expect("differs");
        assert_eq!(apply_edits(a, std::slice::from_ref(&e)), b);
        e
    }

    #[test]
    fn equal_texts_have_no_edit() {
        assert_eq!(minimal_edit("abc", "abc"), None);
    }

    #[test]
    fn prefix_inside_a_scalar_snaps_back() {
        // é is C3 A9 and è is C3 A8: they share their first byte.
        let e = roundtrip("xé", "xè");
        assert_eq!((e.span.start, e.span.end), (1, 3));
        assert_eq!(e.replace, "è");
    }

    #[test]
    fn suffix_inside_a_scalar_snaps_back() {
        // ¡ is C2 A1 and á is C3 A1: they share their last byte.
        let e = roundtrip("¡x", "áx");
        assert_eq!((e.span.start, e.span.end), (0, 2));
        assert_eq!(e.replace, "á");
    }

    #[test]
    fn overlapping_prefix_and_suffix_are_clamped() {
        let e = roundtrip("a\n\n\n\nb", "a\n\nb");
        assert_eq!(e.span.end - e.span.start, 2);
        assert_eq!(e.replace, "");
        roundtrip("aaa", "aaaa");
        roundtrip("aaaa", "a");
    }

    #[test]
    fn missing_final_newline() {
        let e = roundtrip("x", "x\n");
        assert_eq!((e.span.start, e.span.end), (1, 1));
    }
}
