//! The formatter (spec section 14: `agl fmt` and E0010; design note
//! `docs/design/003-formatter.md`).
//!
//! The output depends only on the significant tokens and the comments, plus
//! one bit per comment: whether a newline precedes it. The pipeline is a gate
//! (no syntax errors), comment attachment ([`trivia`]), tree to doc IR
//! ([`build`]), group widths ([`measure`]), layout ([`print`]) and a
//! self-check that re-parses the output ([`normalize`]). Every pass is
//! iterative.

mod build;
mod check;
mod imports;
mod measure;
mod normalize;
mod parens;
mod print;
mod trivia;

#[cfg(test)]
mod tests;

pub use check::check_file;

use crate::diag::{Diagnostic, Severity};
use crate::{Parsed, Root, parse_root};

/// The line width.
pub const WIDTH: usize = 100;

/// Why a source text was not formatted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FmtError {
    /// The source has syntax errors; these are its diagnostics.
    Syntax(Vec<Diagnostic>),
    /// The formatter produced output that fails its self-check. This is a
    /// formatter bug, never a property of the input, so it is not a
    /// `Diagnostic`.
    Internal(String),
}

/// A layout mode: a group prints flat (on one line) or broken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Flat,
    Broken,
}

/// The doc IR: a flat sequence in which nesting is given by matched
/// open and close markers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Doc {
    Text(String),
    Space,
    /// A space when flat, a newline when broken.
    Line,
    /// Nothing when flat, a newline when broken.
    SoftLine,
    HardLine,
    /// A newline and one empty line.
    BlankLine,
    /// The newline after a trailing comment, at continuation indent (+2)
    /// unless another line break follows and sets the indent.
    CommentBreak,
    /// Printed only when the innermost group is broken.
    IfBroken(&'static str),
    /// One empty line, only when the innermost group is broken (F-1).
    BlankIfBroken,
    /// A trailing comment, printed before the next newline.
    LineSuffix(String),
    GroupOpen,
    /// Ends the measured extent of the open group; its mode lasts until
    /// `GroupClose` (a trailing lambda's head, F-20).
    GroupHeadClose,
    GroupClose,
    /// Indents by two columns when the innermost group is broken.
    IndentOpen,
    IndentClose,
    /// Forces a mode for a region: `Broken` is the trailing-lambda `Reset`,
    /// `Flat` holds an interpolation on one line (E0003).
    ModeOpen(Mode),
    ModeClose,
    /// One run of a `"""` block's content (F-24). Its lines are printed at
    /// an absolute indent: four columns right of the line that holds the
    /// opening delimiter, plus each line's own relative indent.
    Block(BlockPart),
}

/// A run of block content between the delimiters and placeholders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BlockPart {
    /// The first run of the literal: the printer fixes the block's base
    /// indent here.
    pub(crate) first: bool,
    /// Text that continues the current line (after a placeholder).
    pub(crate) head: String,
    pub(crate) lines: Vec<BlockLine>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BlockLine {
    Blank,
    /// `rel` columns right of the closing delimiter, then `text`.
    Content {
        rel: usize,
        text: String,
    },
    /// The indent of the closing `"""`.
    Closing,
}

/// Formats a whole source file.
pub fn format(src: &str) -> Result<String, FmtError> {
    let parsed = parse_root(src, Root::File);
    format_parsed(src, &parsed, Root::File)
}

/// Formats `src`, already parsed as `root`. Returns `Syntax` when the parse
/// has errors (a broken tree is never printed), and `Internal` when the
/// output fails the self-check.
pub fn format_parsed(src: &str, parsed: &Parsed, root: Root) -> Result<String, FmtError> {
    if has_errors(parsed) {
        return Err(FmtError::Syntax(parsed.diagnostics.clone()));
    }
    let trivia = trivia::attach(&parsed.tokens);
    let docs = build::build(src, parsed, trivia);
    let sizes = measure::measure(&docs);
    let out = print::print(&docs, &sizes);
    normalize::self_check(src, parsed, &out, root)?;
    Ok(out)
}

pub(crate) fn has_errors(parsed: &Parsed) -> bool {
    parsed
        .diagnostics
        .iter()
        .any(|d| d.severity == Severity::Error)
}
