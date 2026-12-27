//! How a character is spelled in a literal (DOC-SPEC 1 and 13, "Text
//! formats"), for `string.debug` and for the fixes that write one.

use std::fmt::Write as _;

/// Appends `c` as a literal between `quote`s writes it: `quote`, `\` and
/// control characters as escapes, anything else as itself.
pub fn escape(c: char, quote: char, out: &mut String) {
    match c {
        '\\' => out.push_str("\\\\"),
        '\n' => out.push_str("\\n"),
        '\t' => out.push_str("\\t"),
        '\r' => out.push_str("\\r"),
        c if c == quote => {
            out.push('\\');
            out.push(c);
        }
        c if c.is_control() => {
            let _ = write!(out, "\\u{{{:X}}}", u32::from(c));
        }
        c => out.push(c),
    }
}

/// The character literal of `c`.
pub fn char_literal(c: char) -> String {
    let mut out = String::from("'");
    escape(c, '\'', &mut out);
    out.push('\'');
    out
}

#[cfg(test)]
mod tests {
    use super::char_literal;

    #[test]
    fn a_literal_escapes_its_own_quote_only() {
        let all = ['\'', '"', '{', '\\', '\n', '\0', '\u{9F}', 'é'].map(char_literal);
        let want = [
            r"'\''",
            "'\"'",
            "'{'",
            r"'\\'",
            r"'\n'",
            r"'\u{0}'",
            r"'\u{9F}'",
            "'é'",
        ];
        assert_eq!(all, want);
    }
}
