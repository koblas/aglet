//! Breaking a paragraph into lines.

/// Cuts a paragraph into words at its spaces and fills lines of up to `width` characters with
/// them. A word longer than that has a line of its own.
pub fn wrap(paragraph: &str, width: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in paragraph.split(' ').filter(|word| !word.is_empty()) {
        match lines.last_mut() {
            Some(line) if line.chars().count() + 1 + word.chars().count() <= width => {
                line.push(' ');
                line.push_str(word);
            }
            _ => lines.push(word.to_owned()),
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_may_reach_the_width() {
        assert_eq!(wrap("aa bb cc", 5), ["aa bb", "cc"]);
        assert_eq!(wrap("aa bb cc", 4), ["aa", "bb", "cc"]);
    }

    #[test]
    fn long_words_and_runs_of_spaces() {
        assert_eq!(wrap("a  longword   b c ", 4), ["a", "longword", "b c"]);
        assert_eq!(wrap("  ", 4), [""; 0]);
    }
}
