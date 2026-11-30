//! Helpers shared by the integration tests.

/// The first line where `a` and `b` differ, for failure messages.
pub fn first_diff(a: &str, b: &str) -> String {
    let (al, bl): (Vec<_>, Vec<_>) = (a.lines().collect(), b.lines().collect());
    for i in 0..al.len().max(bl.len()) {
        let (x, y) = (al.get(i), bl.get(i));
        if x != y {
            return format!("line {}: got {:?}, expected {:?}", i + 1, x, y);
        }
    }
    "line endings differ".to_string()
}
