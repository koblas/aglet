//! The checker's std listing and the interpreter's natives are one
//! listing (design note 031): every member the checker types runs, and
//! every native names a member the checker types.

use std::collections::BTreeSet;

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
    let stray: Vec<_> = natives.difference(&listed).collect();
    assert!(stray.is_empty(), "natives with no std member: {stray:?}");
}
