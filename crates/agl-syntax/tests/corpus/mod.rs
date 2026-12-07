//! Helpers shared by the corpus harnesses (`examples.rs`, `spec_examples.rs`):
//! each corpus is a directory of `.agl` files with a `manifest.json` and a
//! `known-defects.json` that lists the files that do not parse, with the reason.

use serde::de::{Deserialize, Deserializer, Error, MapAccess, Visitor};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

/// The corpus directory `conformance/<name>`.
pub fn dir(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../conformance")
        .join(name)
}

/// The JSON object in `dir/name`, by key. A key given twice is an error:
/// serde_json would keep the last one and hide the first.
pub fn read_json(dir: &Path, name: &str) -> BTreeMap<String, Value> {
    let text = std::fs::read_to_string(dir.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
    parse_object(&text).unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// A JSON object by key, refusing a key given twice.
pub fn parse_object(text: &str) -> Result<BTreeMap<String, Value>, serde_json::Error> {
    serde_json::from_str::<Unique>(text).map(|u| u.0)
}

/// A JSON object whose keys are all distinct.
struct Unique(BTreeMap<String, Value>);

impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Keys;
        impl<'de> Visitor<'de> for Keys {
            type Value = Unique;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Unique, A::Error> {
                let mut out = BTreeMap::new();
                while let Some((key, value)) = map.next_entry::<String, Value>()? {
                    if out.contains_key(&key) {
                        return Err(A::Error::custom(format!("duplicate key {key:?}")));
                    }
                    out.insert(key, value);
                }
                Ok(Unique(out))
            }
        }
        d.deserialize_map(Keys)
    }
}

/// A failure for each key of the defect list `file` that names no entry of
/// the manifest, so a list cannot outlive the file it excuses.
pub fn stale_keys(
    manifest: &BTreeMap<String, Value>,
    list: &BTreeMap<String, Value>,
    file: &str,
) -> Vec<String> {
    list.keys()
        .filter(|k| !manifest.contains_key(*k))
        .map(|k| format!("{k}: in {file} but not in manifest"))
        .collect()
}

/// How a corpus file's parse squares with `known-defects.json`.
pub enum Listing {
    /// Parses cleanly and is not listed.
    Clean,
    /// Does not parse and is listed, with the reason.
    Excused,
    /// Parses cleanly but is listed: the entry is stale.
    Stale,
    /// Does not parse and is not listed.
    Failed,
}

impl Listing {
    pub fn of(clean: bool, listed: bool) -> Listing {
        match (clean, listed) {
            (true, false) => Listing::Clean,
            (false, true) => Listing::Excused,
            (true, true) => Listing::Stale,
            (false, false) => Listing::Failed,
        }
    }
}

/// The failure for a stale `known-defects.json` entry.
pub fn stale_listing(name: &str) -> String {
    format!("{name}: parses cleanly but is listed in known-defects.json; remove it")
}
