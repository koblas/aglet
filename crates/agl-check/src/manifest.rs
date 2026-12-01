//! The package manifest, `agl.toml` (spec section 3). Only what name
//! resolution needs is read: the package name and the dependency names.

use agl_syntax::{Diagnostic, Keyword, SourceFile, Span};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Debug)]
pub(crate) struct Manifest {
    pub(crate) name: String,
    pub(crate) dependencies: Vec<String>,
}

#[derive(Deserialize)]
struct Raw {
    package: Option<RawPackage>,
    #[serde(default)]
    dependencies: BTreeMap<String, toml::Value>,
}

#[derive(Deserialize)]
struct RawPackage {
    name: Option<toml::Value>,
}

/// Whether `s` can be a module path segment: `[a-z_][a-z0-9_]*`, not `_`
/// alone and not a reserved word.
pub(crate) fn is_module_name(s: &str) -> bool {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) if c.is_ascii_lowercase() || c == '_' => {}
        _ => return false,
    }
    s != "_"
        && Keyword::from_word(s).is_none()
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// Reads the manifest, or returns the one E0999 that explains why it cannot.
pub(crate) fn read(file: &SourceFile) -> Result<Manifest, Diagnostic> {
    let whole = Span::new(0, 0);
    let bad = |msg: String| Diagnostic::error("E0999", whole, msg);
    let raw: Raw = toml::from_str(file.text()).map_err(|e| {
        let span = e
            .span()
            .map_or(whole, |r| Span::new(r.start, r.end.max(r.start)));
        Diagnostic::error(
            "E0999",
            span,
            format!("agl.toml is not valid: {}", e.message()),
        )
    })?;
    let name = match raw.package.and_then(|p| p.name) {
        Some(toml::Value::String(s)) => s,
        Some(_) => return Err(bad("`[package] name` must be a string".into())),
        None => return Err(bad("agl.toml has no `[package] name`".into())),
    };
    if name == "std" {
        return Err(bad(
            "package name `std` is taken by the standard library: choose another name".into(),
        ));
    }
    if !is_module_name(&name) {
        return Err(bad(format!(
            "package name `{name}` is not a module name: it must match `[a-z_][a-z0-9_]*` \
             and not be a reserved word"
        )));
    }
    // A dependency named `std` or after this package could never be
    // imported: those roots resolve first.
    let dependencies = raw
        .dependencies
        .into_keys()
        .filter(|d| d != "std" && *d != name)
        .collect();
    Ok(Manifest { name, dependencies })
}
