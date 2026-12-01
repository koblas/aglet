//! Layout (design 003, pipeline step 6), Wadler/Oppen style.
//!
//! A group is flat if `column + width + tail <= WIDTH`, otherwise broken; a
//! group inside a flat group is flat. Newlines and spaces are emitted lazily,
//! so the output has no trailing spaces and runs of newlines collapse.
//! Trailing comments wait for the next newline. Columns count scalar
//! values. The output ends with exactly one LF.

use super::measure::Sizes;
use super::{Doc, Mode, WIDTH};

struct Printer {
    out: String,
    col: usize,
    indent: Vec<usize>,
    modes: Vec<Mode>,
    /// Newlines waiting for the next text: 1, or 2 for a blank line.
    newlines: u8,
    newline_indent: usize,
    space: bool,
    suffix: Vec<String>,
    /// The indent of the line holding the open block's opening delimiter.
    block_base: usize,
}

impl Printer {
    fn mode(&self) -> Mode {
        self.modes.last().copied().unwrap_or(Mode::Broken)
    }

    fn indent(&self) -> usize {
        self.indent.last().copied().unwrap_or(0)
    }

    fn newline(&mut self, n: u8) {
        self.newlines = self.newlines.max(n);
        self.newline_indent = self.indent();
        self.space = false;
    }

    fn flush_suffix(&mut self) {
        for (i, c) in std::mem::take(&mut self.suffix).iter().enumerate() {
            if i == 0 {
                self.out.push(' ');
            } else {
                self.out.push('\n');
                self.push_indent(self.newline_indent);
            }
            self.out.push_str(c);
        }
    }

    fn push_indent(&mut self, n: usize) {
        self.out.extend(std::iter::repeat_n(' ', n));
    }

    /// Emits what is pending before text: newlines and indent, or a space.
    fn materialize(&mut self) {
        if self.newlines > 0 {
            self.flush_suffix();
            if !self.out.is_empty() {
                for _ in 0..self.newlines {
                    self.out.push('\n');
                }
            }
            self.push_indent(self.newline_indent);
            self.col = self.newline_indent;
            self.newlines = 0;
            self.space = false;
        } else if self.space {
            self.out.push(' ');
            self.col += 1;
            self.space = false;
        }
    }

    /// A run of block content (F-24).
    fn block(&mut self, b: &super::BlockPart) {
        self.materialize();
        if b.first {
            let line = self.out.rsplit('\n').next().unwrap_or_default();
            self.block_base = line.len() - line.trim_start_matches(' ').len();
        }
        self.out.push_str(&b.head);
        self.col += b.head.chars().count();
        let at = self.block_base + 4;
        for line in &b.lines {
            self.out.push('\n');
            self.col = 0;
            match line {
                super::BlockLine::Blank => {}
                super::BlockLine::Content { rel, text } => {
                    self.push_indent(at + rel);
                    self.out.push_str(text);
                    self.col = at + rel + text.chars().count();
                }
                super::BlockLine::Closing => {
                    self.push_indent(at);
                    self.col = at;
                }
            }
        }
    }

    fn text(&mut self, s: &str) {
        self.materialize();
        self.out.push_str(s);
        self.col += s.chars().count();
    }
}

pub(crate) fn print(docs: &[Doc], sizes: &Sizes) -> String {
    let mut p = Printer {
        out: String::new(),
        col: 0,
        indent: Vec::new(),
        modes: Vec::new(),
        newlines: 0,
        newline_indent: 0,
        space: false,
        suffix: Vec::new(),
        block_base: 0,
    };
    for (k, d) in docs.iter().enumerate() {
        match d {
            Doc::Text(s) => p.text(s),
            Doc::Block(b) => p.block(b),
            Doc::Space => {
                if p.newlines == 0 {
                    p.space = true;
                }
            }
            Doc::Line => match p.mode() {
                Mode::Flat => {
                    if p.newlines == 0 {
                        p.space = true;
                    }
                }
                Mode::Broken => p.newline(1),
            },
            Doc::SoftLine => {
                if p.mode() == Mode::Broken {
                    p.newline(1);
                }
            }
            Doc::HardLine => p.newline(1),
            Doc::BlankLine => p.newline(2),
            Doc::CommentBreak => {
                p.newline(1);
                p.newline_indent = p.indent() + 2;
            }
            Doc::BlankIfBroken => {
                if p.mode() == Mode::Broken {
                    p.newline(2);
                }
            }
            Doc::IfBroken(s) => {
                if p.mode() == Mode::Broken {
                    p.space = false;
                    p.text(s);
                }
            }
            Doc::LineSuffix(c) => p.suffix.push(c.clone()),
            Doc::GroupOpen => {
                let mode = if p.mode() == Mode::Flat {
                    Mode::Flat
                } else {
                    let col = if p.newlines > 0 {
                        p.newline_indent
                    } else {
                        p.col + usize::from(p.space)
                    };
                    let w = sizes.width.get(k).copied().unwrap_or(0);
                    let t = sizes.tail.get(k).copied().unwrap_or(0);
                    if col.saturating_add(w).saturating_add(t) <= WIDTH {
                        Mode::Flat
                    } else {
                        Mode::Broken
                    }
                };
                p.modes.push(mode);
            }
            Doc::GroupClose | Doc::ModeClose => {
                p.modes.pop();
            }
            Doc::GroupHeadClose => {}
            Doc::IndentOpen => {
                let step = if p.mode() == Mode::Broken { 2 } else { 0 };
                p.indent.push(p.indent() + step);
            }
            Doc::IndentClose => {
                p.indent.pop();
            }
            Doc::ModeOpen(m) => p.modes.push(*m),
        }
    }
    p.flush_suffix();
    let mut out = p.out;
    while out.ends_with('\n') || out.ends_with(' ') {
        out.pop();
    }
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::measure::measure;
    use super::*;

    /// `x` repeated so that a flat list `head(aaa, bbb)` ends at `end`.
    fn list_ending_at(end: usize) -> Vec<Doc> {
        // "f(" + a + ", " + b + ")" = end, with b fixed at 3 columns.
        let a = "a".repeat(end - 2 - 2 - 3 - 1);
        vec![
            Doc::Text("f".into()),
            Doc::GroupOpen,
            Doc::Text("(".into()),
            Doc::IndentOpen,
            Doc::SoftLine,
            Doc::Text(a),
            Doc::Text(",".into()),
            Doc::Line,
            Doc::Text("bbb".into()),
            Doc::IfBroken(","),
            Doc::IndentClose,
            Doc::SoftLine,
            Doc::Text(")".into()),
            Doc::GroupClose,
        ]
    }

    fn render(docs: &[Doc]) -> String {
        print(docs, &measure(docs))
    }

    #[test]
    fn group_ending_at_99_and_100_is_flat() {
        for end in [99, 100] {
            let out = render(&list_ending_at(end));
            assert_eq!(out.lines().count(), 1, "{end}: {out}");
            assert_eq!(out.trim_end().chars().count(), end);
        }
    }

    #[test]
    fn group_ending_at_101_breaks() {
        let out = render(&list_ending_at(101));
        let lines: Vec<_> = out.lines().collect();
        assert_eq!(lines.len(), 4, "{out}");
        assert_eq!(lines.get(2).copied(), Some("  bbb,"));
    }

    #[test]
    fn tail_counts_toward_the_limit() {
        // A 99-column group followed by two columns of text breaks.
        let mut docs = list_ending_at(99);
        docs.push(Doc::Text("?;".into()));
        assert!(render(&docs).lines().count() > 1);
        // A trailing comment after the group does not count (F-21).
        let mut docs = list_ending_at(99);
        docs.push(Doc::LineSuffix("// a comment".into()));
        let out = render(&docs);
        assert_eq!(out.lines().count(), 1, "{out}");
        assert!(out.ends_with(") // a comment\n"));
    }

    #[test]
    fn scalars_not_bytes() {
        let mut docs = list_ending_at(100);
        if let Some(Doc::Text(s)) = docs.get_mut(5) {
            *s = "é".repeat(s.chars().count());
        }
        assert_eq!(render(&docs).lines().count(), 1);
    }

    #[test]
    fn comment_inside_group_breaks_it() {
        let mut docs = list_ending_at(20);
        docs.insert(7, Doc::LineSuffix("// c".into()));
        let out = render(&docs);
        assert!(out.contains(", // c\n"), "{out}");
    }
}
