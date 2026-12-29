//! Numbers written as plain digits.

/// Reads one to `max_len` digits. There is no sign, and leading zeros are allowed.
pub fn whole(text: &str, max_len: usize) -> Option<i64> {
    if text.is_empty() || text.len() > max_len || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// Reads digits that may have a point and one to `places` decimals after them, as a count of the
/// smallest unit those places can hold: with two places, `12.5` is 1250.
pub fn decimal(text: &str, max_whole_len: usize, places: usize) -> Option<i64> {
    let (units, decimals) = match text.split_once('.') {
        Some((units, decimals)) => (units, whole(decimals, places).map(|_| decimals)?),
        None => (text, ""),
    };
    let units = whole(units, max_whole_len)?;
    format!("{units}{decimals:0<places$}").parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_takes_only_digits_up_to_the_length() {
        assert_eq!(whole("007", 3), Some(7));
        for bad in ["", "1234", "+1", "-1", "1 ", "a"] {
            assert_eq!(whole(bad, 3), None, "{bad:?}");
        }
    }

    #[test]
    fn decimal_scales_to_the_places() {
        assert_eq!(decimal("12", 3, 2), Some(1200));
        assert_eq!(decimal("12.5", 3, 2), Some(1250));
        assert_eq!(decimal("0.000999", 3, 6), Some(999));
        for bad in ["", ".5", "1.", "1.234", "1234", "1.2.3", "1.-2"] {
            assert_eq!(decimal(bad, 3, 2), None, "{bad:?}");
        }
    }
}
