//! Constant bytes as static string buffers (BK-19), laid out as the runtime
//! lays out its own: `agl-rt`'s `count::text_buf` and `positions`, whose
//! constants these are. A buffer of more than [`BLOCK`] bytes has a word
//! before its count that says what is known of its text, and what is known
//! of a literal is all there is, so nothing writes to it at run time.

use super::{STATIC_COUNT, c_bytes};
use std::fmt::Write as _;

const BLOCK: usize = 256;
/// The state of a buffer that is all ASCII; the rest of the word is its
/// length.
const ASCII: usize = 1;
/// The state of one with a table; the rest is how far the table is from the
/// word. A distance needs no relocation when the program is loaded.
const LITERAL: usize = 7;

/// The bytes of constant `s`, number `ix`, as a `ptr` operand.
pub(super) fn text_at(ix: usize, s: &[u8]) -> String {
    let words = if s.len() > BLOCK { 2 } else { 1 };
    format!("getelementptr inbounds (i8, ptr @s{ix}, i64 {})", 8 * words)
}

/// The definition of constant `s`, number `ix`, and of its table, if any.
pub(super) fn define(ix: usize, s: &[u8]) -> String {
    let mut out = String::new();
    let mut words = format!("i64 {STATIC_COUNT}");
    if s.len() > BLOCK {
        let text = if s.is_ascii() {
            (s.len() << 3 | ASCII).to_string()
        } else {
            let t = table(s);
            let n = t.len();
            let t: Vec<String> = t.iter().map(|w| format!("i64 {w}")).collect();
            let _ = writeln!(
                out,
                "@s{ix}t = private unnamed_addr constant [{n} x i64] [{}], align 8",
                t.join(", ")
            );
            format!(
                "add (i64 sub (i64 ptrtoint (ptr @s{ix}t to i64), i64 ptrtoint (ptr @s{ix} to i64)), i64 {LITERAL})"
            )
        };
        words = format!("i64 {text}, {words}");
    }
    let (w, n) = (if s.len() > BLOCK { 2 } else { 1 }, s.len());
    let _ = writeln!(
        out,
        "@s{ix} = private unnamed_addr constant {{ [{w} x i64], [{n} x i8] }} {{ [{w} x i64] [{words}], [{n} x i8] c\"{}\" }}, align 8",
        c_bytes(s)
    );
    out
}

/// The table of `s`: `{ count, chars, blocks, before[…], block_of[…] }`,
/// how many characters start before each block, then the block of each
/// [`BLOCK`]th character.
fn table(s: &[u8]) -> Vec<i64> {
    let (mut before, mut block_of, mut chars) = (Vec::new(), Vec::new(), 0);
    for (k, block) in s.chunks(BLOCK).enumerate() {
        before.push(chars as i64);
        chars += block.iter().filter(|c| **c & 0xC0 != 0x80).count();
        while block_of.len() * BLOCK < chars {
            block_of.push(k as i64);
        }
    }
    let mut out = vec![STATIC_COUNT, chars as i64, before.len() as i64];
    out.extend(before);
    out.extend(block_of);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_counts_the_characters_of_each_block() {
        // 300 characters of two bytes: 128 to a block, and character 256 is
        // the first of the third.
        let t = table("é".repeat(300).as_bytes());
        assert_eq!(t, [STATIC_COUNT, 300, 3, 0, 128, 256, 0, 2]);
    }

    #[test]
    fn only_a_buffer_of_more_than_a_block_has_a_word_for_its_text() {
        let short = "x".repeat(256);
        assert!(text_at(3, short.as_bytes()).ends_with("@s3, i64 8)"));
        assert!(define(3, short.as_bytes()).contains("{ [1 x i64] [i64 4611686018427387904],"));
        let ascii = "x".repeat(257);
        assert!(text_at(3, ascii.as_bytes()).ends_with("@s3, i64 16)"));
        assert!(
            define(3, ascii.as_bytes()).contains("[2 x i64] [i64 2057, i64 4611686018427387904]")
        );
        let mixed = define(3, "é".repeat(129).as_bytes());
        assert!(mixed.starts_with("@s3t = private unnamed_addr constant [6 x i64] "));
    }
}
