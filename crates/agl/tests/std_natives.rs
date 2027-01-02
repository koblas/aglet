//! The checker's std listing and the interpreter's natives are one
//! listing (design note 031): every member the checker types runs, and
//! every native names a member the checker types.

use std::collections::BTreeSet;

/// The operations lowering makes for capability types (design 1095),
/// which no program can name.
const MADE: [(&str, &str); 2] = [("Io", "in"), ("Io", "scope")];

#[test]
fn every_std_member_has_a_native() {
    let natives: BTreeSet<(String, String)> = agl_interp::native_members()
        .into_iter()
        .map(|(o, n)| (o.to_string(), n.to_string()))
        .collect();
    let listed: BTreeSet<(String, String)> = agl_check::std_members().into_iter().collect();

    let missing: Vec<_> = listed
        .iter()
        .filter(|(o, n)| !natives.contains(&(o.clone(), n.clone())))
        .collect();
    assert!(missing.is_empty(), "members with no native: {missing:?}");

    assert!(
        listed.len() > 200 && natives.len() > 200,
        "{} {}",
        listed.len(),
        natives.len()
    );
    let stray: Vec<_> = natives
        .difference(&listed)
        .filter(|(o, n)| !MADE.contains(&(o.as_str(), n.as_str())))
        .collect();
    assert!(stray.is_empty(), "natives with no std member: {stray:?}");
}
