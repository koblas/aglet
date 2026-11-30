//! Byte spans and the mapping from byte offsets to line and column.

use serde::Serialize;

/// A half-open byte range `[start, end)` into one source file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Span {
    pub start: u32,
    pub end: u32,
}

impl Span {
    /// Offsets past `u32::MAX` saturate. `lex` refuses sources that large,
    /// so no span built from a lexed file reaches the limit.
    pub fn new(start: usize, end: usize) -> Self {
        debug_assert!(start <= end);
        Span {
            start: u32::try_from(start).unwrap_or(u32::MAX),
            end: u32::try_from(end).unwrap_or(u32::MAX),
        }
    }

    pub fn range(self) -> std::ops::Range<usize> {
        self.start as usize..self.end as usize
    }

    pub fn len(self) -> usize {
        self.end.saturating_sub(self.start) as usize
    }

    pub fn is_empty(self) -> bool {
        self.start >= self.end
    }
}

/// A 1-based position. Columns count Unicode scalar values (spec section 14).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct LineCol {
    pub line: u32,
    pub col: u32,
}

/// Bytes between column checkpoints, so `line_col` stays cheap on long lines.
const CHECKPOINT_BYTES: usize = 256;

/// One source file, its line table, and column checkpoints.
#[derive(Clone, Debug)]
pub struct SourceFile {
    name: String,
    text: String,
    line_starts: Vec<usize>,
    /// `(byte offset, 0-based column)` at every line start and then about
    /// every `CHECKPOINT_BYTES` bytes, sorted by offset.
    checkpoints: Vec<(usize, u32)>,
}

impl SourceFile {
    /// Lines end only at LF; a lone CR is not a line break.
    pub fn new(name: impl Into<String>, text: impl Into<String>) -> Self {
        let text = text.into();
        let mut line_starts = vec![0];
        let mut checkpoints = vec![(0, 0)];
        let mut col: u32 = 0;
        let mut last = 0;
        for (i, c) in text.char_indices() {
            if i - last >= CHECKPOINT_BYTES {
                checkpoints.push((i, col));
                last = i;
            }
            if c == '\n' {
                line_starts.push(i + 1);
                checkpoints.push((i + 1, 0));
                last = i + 1;
                col = 0;
            } else {
                col = col.saturating_add(1);
            }
        }
        SourceFile {
            name: name.into(),
            text,
            line_starts,
            checkpoints,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// The text under `span`, or "" if the span is not on char boundaries.
    pub fn slice(&self, span: Span) -> &str {
        self.text.get(span.range()).unwrap_or_default()
    }

    pub fn line_col(&self, offset: u32) -> LineCol {
        let mut offset = (offset as usize).min(self.text.len());
        while !self.text.is_char_boundary(offset) {
            offset -= 1;
        }
        let line = self
            .line_starts
            .partition_point(|&s| s <= offset)
            .saturating_sub(1);
        let cp = self
            .checkpoints
            .partition_point(|&(o, _)| o <= offset)
            .saturating_sub(1);
        let (from, col) = self.checkpoints.get(cp).copied().unwrap_or((0, 0));
        let extra = self.text.get(from..offset).map_or(0, |s| s.chars().count());
        LineCol {
            line: u32::try_from(line + 1).unwrap_or(u32::MAX),
            col: col
                .saturating_add(u32::try_from(extra).unwrap_or(u32::MAX))
                .saturating_add(1),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_col_counts_scalars() {
        let f = SourceFile::new("t.agl", "ab\nδx\n");
        assert_eq!(f.line_col(0), LineCol { line: 1, col: 1 });
        assert_eq!(f.line_col(3), LineCol { line: 2, col: 1 });
        // 'δ' is two bytes; 'x' is the second scalar on line 2.
        assert_eq!(f.line_col(5), LineCol { line: 2, col: 2 });
        assert_eq!(f.line_col(7), LineCol { line: 3, col: 1 });
    }

    #[test]
    fn checkpoints_agree_with_a_full_count() {
        let line: String = "aδ".repeat(400);
        let text = format!("{line}\n{line}");
        let f = SourceFile::new("t.agl", text.clone());
        for (i, _) in text.char_indices() {
            let start = text
                .get(..i)
                .and_then(|s| s.rfind('\n'))
                .map_or(0, |n| n + 1);
            let col = text.get(start..i).map_or(0, |s| s.chars().count()) + 1;
            assert_eq!(f.line_col(i as u32).col as usize, col, "offset {i}");
        }
    }

    #[test]
    fn lone_cr_is_not_a_line_break() {
        let f = SourceFile::new("t.agl", "a\rb");
        assert_eq!(f.line_col(2), LineCol { line: 1, col: 3 });
    }
}
