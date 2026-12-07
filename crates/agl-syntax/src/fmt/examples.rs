//! Doc-comment examples in canonical form (DOC-SPEC 12 and 14; design
//! `428-doc-example-formatting.md`, F-28 to F-30). An example's body is
//! formatted as the body of its test function at the width left after the
//! comment's indent and `/// `, then re-indented under `/// `. Its fences are
//! spelled ```` /// ``` ````, and a fence left open is closed. The body is
//! read by [`example_body`], as the checker reads it, so formatting changes
//! it only by formatting it: a plain `//` line inside an example is a code
//! comment of its body and is written `/// //` (ruling #444), and a blank
//! line is a blank body line.
//!
//! Left as written: prose, tagged fences, and a body that does not stand
//! alone (the checker reports its parse error).

use super::{FmtError, WIDTH, format_at};
use crate::doc_examples::{
    WRAPPER, body_text, doc_groups, doc_lines, example_body, example_parses, fences, line_starts,
    wrapped,
};
use crate::{Parsed, Root, parse_root};

const FENCE: &str = "```";

/// One rewritten example: its first and last line in the text, and the
/// lines that replace them.
type Rewrite = (usize, usize, Vec<String>);

/// `out`, the formatting of `src`, with each example in canonical form.
/// `parsed` and `again` are their parses. Each body is read from `src`:
/// the doc lines of `out` lost their trailing white space (F-11), which a
/// block string's line keeps as part of its value.
pub(super) fn format_examples(
    src: &str,
    parsed: &Parsed,
    out: &str,
    again: &Parsed,
) -> Result<String, FmtError> {
    let groups = doc_groups(again);
    if groups.is_empty() {
        return Ok(out.to_string());
    }
    // The self-check found the same doc tokens in both, so the comments
    // and their examples pair up one for one.
    let mismatch = || FmtError::Internal("formatting moved a doc comment's examples".into());
    let src_groups = doc_groups(parsed);
    if src_groups.len() != groups.len() {
        return Err(mismatch());
    }
    let (starts, src_starts) = (line_starts(out), line_starts(src));
    let lines: Vec<&str> = out.split('\n').collect();
    let src_lines: Vec<&str> = src.split('\n').collect();
    let mut rewrites: Vec<Rewrite> = Vec::new();
    for ((_, toks), (_, src_toks)) in groups.iter().zip(&src_groups) {
        let fenced = fences(&doc_lines(out, again, &starts, toks));
        let src_fenced = fences(&doc_lines(src, parsed, &src_starts, src_toks));
        if fenced.len() != src_fenced.len() {
            return Err(mismatch());
        }
        for ((open, close, body), (src_open, src_close, src_body)) in
            fenced.into_iter().zip(src_fenced)
        {
            let (Some((last, _)), Some((_, src_run))) = (
                example_body(&lines, open, close, &body),
                example_body(&src_lines, src_open, src_close, &src_body),
            ) else {
                continue;
            };
            let text = body_text(&src_lines, &src_run);
            if let Some(r) = example(&lines, open, last, &text)? {
                rewrites.push(r);
            }
        }
    }
    if rewrites.is_empty() {
        return Ok(out.to_string());
    }
    rewrites.sort_by_key(|r| r.0);
    let mut spliced: Vec<&str> = Vec::with_capacity(lines.len());
    let mut pending = rewrites.iter().peekable();
    let mut i = 0;
    while let Some(&line) = lines.get(i) {
        match pending.next_if(|r| r.0 == i) {
            Some((_, last, new)) => {
                spliced.extend(new.iter().map(String::as_str));
                i = (*last).max(i) + 1;
            }
            None => {
                spliced.push(line);
                i += 1;
            }
        }
    }
    Ok(spliced.join("\n"))
}

/// The canonical lines of the example of `lines` from line `open` to
/// `last`, with `text` its body's source, or `None` when it is left as
/// written or already canonical.
fn example(
    lines: &[&str],
    open: usize,
    last: usize,
    text: &str,
) -> Result<Option<Rewrite>, FmtError> {
    let Some(indent) = lines
        .get(open)
        .map(|l| l.len() - l.trim_start_matches(' ').len())
    else {
        return Ok(None);
    };
    let doc_prefix = format!("{}///", " ".repeat(indent));
    if !example_parses(text) {
        return Ok(None);
    }
    let width = WIDTH.saturating_sub(indent + 4) + 2;
    let fence = format!("{doc_prefix} {FENCE}");
    let mut new = vec![fence.clone()];
    for l in canonical_body(text, width)? {
        new.push(if l.is_empty() {
            doc_prefix.clone()
        } else {
            format!("{doc_prefix} {l}")
        });
    }
    new.push(fence);
    let old = lines.get(open..=last).unwrap_or_default();
    if old.len() == new.len() && old.iter().zip(&new).all(|(a, b)| a == b) {
        return Ok(None);
    }
    Ok(Some((open, last, new)))
}

/// The lines of `body` formatted as the body of its test function at line
/// width `width`, de-indented to column 0.
fn canonical_body(body: &str, width: usize) -> Result<Vec<String>, FmtError> {
    let text = wrapped(body);
    let parsed = parse_root(&text, Root::File);
    let out = match format_at(&text, &parsed, Root::File, width, false) {
        Ok(out) => out,
        Err(FmtError::Syntax(_)) => {
            return Err(FmtError::Internal(
                "an example body that parses alone does not parse in its test function".to_string(),
            ));
        }
        Err(e) => return Err(e),
    };
    let shape = || FmtError::Internal("an example's test function has an unexpected layout".into());
    let mut lines = out.lines().skip_while(|l| !l.starts_with(WRAPPER));
    let header = lines.next().ok_or_else(shape)?;
    if header != WRAPPER {
        // A function on one line: `{ x }`, or `{}` for an empty body.
        let inner = header
            .strip_prefix(WRAPPER)
            .and_then(|r| r.strip_suffix('}'))
            .ok_or_else(shape)?
            .trim();
        return Ok(if inner.is_empty() {
            Vec::new()
        } else {
            vec![inner.to_string()]
        });
    }
    let mut rest: Vec<&str> = lines.collect();
    if rest.pop() != Some("}") {
        return Err(shape());
    }
    rest.into_iter()
        .map(|l| {
            if l.is_empty() {
                Ok(String::new())
            } else {
                l.strip_prefix("  ").map(str::to_string).ok_or_else(shape)
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::fmt::format;

    fn file(doc: &str) -> String {
        format!("module m\n\n{doc}pub fn f() -> Int {{ 1 }}\n")
    }

    #[test]
    fn a_body_is_formatted_and_its_fences_closed() {
        let src = file("/// ```\n///   let x   =  f( )\n/// t.equal(x,want: 1)\n");
        let want = file("/// ```\n/// let x = f()\n/// t.equal(x, want: 1)\n/// ```\n");
        assert_eq!(format(&src), Ok(want));
    }

    #[test]
    fn formatting_a_file_with_examples_twice_changes_nothing() {
        let src = file(
            "/// Doc.\n///\n///```\n///\n/// let total = f() + f()+f()\n///\n/// return\n\
             ///```\n///\n/// ```   \n/// t.check( f() == 1 )\n/// ```\n/// ```\n",
        );
        let once = format(&src).expect("formats");
        assert_eq!(format(&once), Ok(once.clone()));
        assert!(
            once.contains("/// let total = f() + f() + f()\n/// ```\n"),
            "{once}"
        );
    }

    /// The flat line of an example call `len` columns wide, and a file with
    /// it in the doc comment of a member at indent 2.
    fn member_call(len: usize) -> (String, String) {
        let line = format!("  /// t.check({})", "a".repeat(len - 9));
        let src = format!(
            "module m\n\ntype P = {{ a: Int }}\n\nimpl P {{\n  /// ```\n{line}\n  /// ```\n  \
             pub fn f(self) -> Int {{ 1 }}\n}}\n"
        );
        (line, src)
    }

    #[test]
    fn a_body_breaks_at_the_width_left_after_its_indent() {
        // At indent 2, `  /// ` leaves 94 columns.
        let (line, src) = member_call(94);
        assert!(
            format(&src)
                .expect("formats")
                .contains(&format!("{line}\n"))
        );
        let (line, src) = member_call(95);
        let out = format(&src).expect("formats");
        assert!(!out.contains(&line), "{out}");
        assert!(out.contains("  /// t.check(\n  ///   aaa"), "{out}");
    }

    #[test]
    fn a_block_string_line_in_a_body_keeps_its_trailing_spaces() {
        let body = |call: &str| {
            file(&format!(
                "/// ```\n/// let s = \"\"\"\n///     a   \n///     b\"\"\"\n/// {call}\n/// ```\n"
            ))
        };
        let want = body("t.equal(s, want: s)");
        assert_eq!(format(&body("t.equal(s,want: s)")), Ok(want.clone()));
        assert_eq!(format(&want), Ok(want));
    }

    #[test]
    fn a_plain_comment_line_inside_an_example_joins_its_body() {
        let src = file("/// ```\n/// let   y = 2\n// why\n/// t.equal(y, want: 2)\n/// ```\n");
        let want = file("/// ```\n/// let y = 2\n/// // why\n/// t.equal(y, want: 2)\n/// ```\n");
        assert_eq!(format(&src), Ok(want.clone()));
        assert_eq!(format(&want), Ok(want));
    }

    /// Formats `src` and checks that formatting again changes nothing.
    fn settled(src: &str) -> String {
        let once = format(src).expect("formats");
        assert_eq!(format(&once), Ok(once.clone()));
        once
    }

    #[test]
    fn a_blank_line_inside_an_example_is_a_body_line_and_settles_in_one_pass() {
        let out = settled(
            "module m\n\n/// ```\n/// let   y = 1\n\n/// let   z = 2\n/// ```\npub fn f() -> Int { 1 }\n",
        );
        assert!(
            out.contains("/// let y = 1\n///\n/// let z = 2\n/// ```\n"),
            "{out}"
        );
    }

    #[test]
    fn a_comment_line_inside_a_block_string_stays_in_its_value() {
        let out = settled(&file(
            "/// ```\n/// let s = \"\"\"\n// not content\n///     a\"\"\"\n/// t.equal(s,want: \"a\")\n/// ```\n",
        ));
        assert!(
            out.contains("/// let s = \"\"\"\n///     // not content\n///         a\"\"\"\n"),
            "{out}"
        );
    }

    #[test]
    fn an_unclosed_body_that_does_not_parse_gets_no_fence() {
        let src = file("/// ```\n/// t.equal(f(), want: )\n");
        assert_eq!(format(&src), Ok(src.clone()));
    }

    #[test]
    fn a_body_that_does_not_stand_alone_is_left_as_written() {
        let src = file("/// ```\n/// }\n/// fn test_x(t: Test) {\n/// ```\n");
        assert_eq!(format(&src), Ok(src.clone()));
    }
}
