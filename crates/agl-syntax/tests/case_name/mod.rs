//! The case-name rule shared by the conformance harnesses.

/// A case's kind digit, `0` (accept) or `1` (reject), when its name has
/// the form `XNNN-name`: four digits, a `-`, then a name (decision C-4).
pub fn case_class(name: &str) -> Option<char> {
    let b = name.as_bytes();
    let well_formed = b.len() > 5
        && b.get(..4).is_some_and(|d| d.iter().all(u8::is_ascii_digit))
        && b.get(4) == Some(&b'-');
    b.first()
        .filter(|&&c| well_formed && matches!(c, b'0' | b'1'))
        .map(|&c| char::from(c))
}

#[cfg(test)]
mod tests {
    use super::case_class;

    #[test]
    fn only_four_digit_names_have_a_kind() {
        assert_eq!(case_class("0034-x"), Some('0'));
        assert_eq!(case_class("1092-union"), Some('1'));
        assert_eq!(case_class("1034-é"), Some('1'));
        for bad in [
            "034-x", "192-x", "0034", "0034-", "2034-x", "00a4-x", "10345-x", "",
        ] {
            assert_eq!(case_class(bad), None, "{bad}");
        }
    }
}
