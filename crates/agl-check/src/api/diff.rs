//! `agl api --diff` (spec section 3): the change between two sets of
//! interface files, labelled patch, minor or major.
//!
//! Entries are matched by module and key. A removed entry or a changed one
//! is major, except a change that only adds a `@deprecated` attribute or
//! changes a deprecated function's shown body, which is minor; an added
//! entry is minor; anything else is a patch. Attribute
//! lines, like `///` lines, lead the entry below them.

use super::ApiFile;
use std::collections::BTreeMap;

/// The size of a change, smallest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Label {
    Patch,
    Minor,
    Major,
}

impl Label {
    pub fn as_str(self) -> &'static str {
        match self {
            Label::Patch => "patch",
            Label::Minor => "minor",
            Label::Major => "major",
        }
    }
}

/// What happened to one entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Removed,
    Changed,
    /// Only a `@deprecated` attribute was added, or the body a deprecated
    /// function shows changed.
    Deprecated,
}

impl ChangeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ChangeKind::Added => "added",
            ChangeKind::Removed => "removed",
            ChangeKind::Changed => "changed",
            ChangeKind::Deprecated => "deprecated",
        }
    }

    pub fn label(self) -> Label {
        match self {
            ChangeKind::Added | ChangeKind::Deprecated => Label::Minor,
            ChangeKind::Removed | ChangeKind::Changed => Label::Major,
        }
    }
}

/// One changed entry: its module path, its key and what happened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub module: String,
    pub key: String,
    pub kind: ChangeKind,
}

/// One entry of an interface file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// `discounted`, `Money`, `Money.usd`, `impl Show for Money`.
    pub key: String,
    pub text: String,
}

/// The module path and entries of one interface file. A file that does not
/// start with a `module` line has an empty module path. An entry's `///`
/// lines are part of its text; its key comes from its first other line.
/// A line `wire` is the `wire` block's heading, not an entry: each entry
/// after it is keyed `wire <Name>`.
pub fn entries(text: &str) -> (String, Vec<Entry>) {
    let mut module = String::new();
    let mut out: Vec<Entry> = Vec::new();
    let mut owner = String::new();
    let mut blank = true;
    let mut docs: Vec<&str> = Vec::new();
    // Past the `wire` heading (design 167).
    let mut wire = false;
    for line in text.lines() {
        if line.trim().is_empty() {
            blank = true;
            docs.clear();
            continue;
        }
        if (blank || !docs.is_empty()) && (line.starts_with("///") || line.starts_with('@')) {
            docs.push(line);
            blank = false;
            continue;
        }
        let starts =
            (blank || !docs.is_empty()) && line.starts_with(|c: char| c.is_ascii_alphabetic());
        blank = false;
        if starts {
            if let Some(path) = line.strip_prefix("module ")
                && out.is_empty()
                && module.is_empty()
            {
                module = path.trim().to_string();
                docs.clear();
                continue;
            }
            if line == "wire" {
                wire = true;
                docs.clear();
                continue;
            }
            let (key, ty) = if wire {
                (format!("wire {}", wire_name(line)), None)
            } else {
                key_of(line, &owner)
            };
            if let Some(ty) = ty {
                owner = ty;
            }
            let mut text = docs.join("\n");
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(line);
            docs.clear();
            out.push(Entry { key, text });
            continue;
        }
        let pending = std::mem::take(&mut docs);
        if let Some(e) = out.last_mut() {
            for l in pending.into_iter().chain([line]) {
                e.text.push('\n');
                e.text.push_str(l);
            }
        }
    }
    (module, out)
}

/// The key of an entry whose first line is `line`, and the type it
/// declares, if any. A method line (`fn m(self…)`) belongs to `owner`.
fn key_of(line: &str, owner: &str) -> (String, Option<String>) {
    if line.starts_with("impl") {
        return (line.trim().to_string(), None);
    }
    let words: Vec<&str> = line.split_whitespace().collect();
    let name_after = |kw: &str| {
        words
            .iter()
            .position(|w| *w == kw)
            .and_then(|i| words.get(i + 1))
            .map(|w| ident(w))
    };
    if words.first() == Some(&"fn") {
        let name = name_after("fn").unwrap_or_default();
        return (format!("{owner}.{name}"), None);
    }
    if words.first() == Some(&"pub") {
        for kw in ["type", "interface"] {
            if let Some(name) = name_after(kw) {
                return (name.clone(), Some(name));
            }
        }
        for kw in ["fn", "let"] {
            if let Some(name) = name_after(kw) {
                return (name, None);
            }
        }
    }
    // `Money.usd(…)` or `Money.zero: Money`.
    (ident_path(line), None)
}

/// The type a `wire` entry's first line declares: `Secret` in
/// `type Secret = …` and in `pub opaque type Secret = …`.
fn wire_name(line: &str) -> String {
    let mut words = line.split_whitespace();
    words
        .by_ref()
        .find(|w| *w == "type")
        .and(words.next())
        .map(ident)
        .unwrap_or_else(|| ident_path(line))
}

/// The leading identifier of `w`.
fn ident(w: &str) -> String {
    w.chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect()
}

/// The leading dotted identifier of `line`.
fn ident_path(line: &str) -> String {
    line.chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '.')
        .collect()
}

/// The changes from `old` to `new`, and their label. Files are matched by
/// the module path each declares, so a moved directory compares by module.
/// Entries that share a module and key are matched in order (API-D6), so
/// a change to the second of two is not lost.
pub fn classify(old: &[ApiFile], new: &[ApiFile]) -> (Label, Vec<Change>) {
    type Index = BTreeMap<(String, String, usize), String>;
    let index = |files: &[ApiFile]| -> Index {
        let mut m = Index::new();
        let mut seen: BTreeMap<(String, String), usize> = BTreeMap::new();
        for f in files {
            let (module, es) = entries(&f.text);
            for e in es {
                let n = seen.entry((module.clone(), e.key.clone())).or_default();
                m.insert((module.clone(), e.key, *n), e.text);
                *n += 1;
            }
        }
        m
    };
    let (old, new) = (index(old), index(new));
    let mut changes = Vec::new();
    for ((module, key, n), text) in &old {
        let kind = match new.get(&(module.clone(), key.clone(), *n)) {
            None => ChangeKind::Removed,
            Some(t) if without_docs(t) == without_docs(text) => continue,
            // Adding `@deprecated`, or changing a deprecated function's
            // shown body, is minor; removing the attribute is not.
            Some(t)
                if t.lines().any(deprecation_line)
                    && without_deprecation(&without_docs(t))
                        == without_deprecation(&without_docs(text)) =>
            {
                ChangeKind::Deprecated
            }
            Some(_) => ChangeKind::Changed,
        };
        changes.push(Change {
            module: module.clone(),
            key: key.clone(),
            kind,
        });
    }
    for (module, key, n) in new.keys() {
        if !old.contains_key(&(module.clone(), key.clone(), *n)) {
            changes.push(Change {
                module: module.clone(),
                key: key.clone(),
                kind: ChangeKind::Added,
            });
        }
    }
    changes.sort_by(|a, b| (&a.module, &a.key).cmp(&(&b.module, &b.key)));
    let label = changes
        .iter()
        .map(|c| c.kind.label())
        .max()
        .unwrap_or(Label::Patch);
    (label, changes)
}

/// An entry's text without its `///` lines: a doc edit is not an API change.
fn without_docs(text: &str) -> String {
    text.lines()
        .filter(|l| !l.trim_start().starts_with("///"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Whether `line` is a `@deprecated` attribute line.
fn deprecation_line(line: &str) -> bool {
    let l = line.trim_start();
    l == "@deprecated" || l.starts_with("@deprecated(")
}

/// An entry's text with its `@deprecated` attribute line removed, and a
/// function's shown body with it.
fn without_deprecation(text: &str) -> String {
    let kept = text
        .lines()
        .filter(|l| !deprecation_line(l))
        .collect::<Vec<_>>()
        .join("\n");
    without_body(&kept)
}

/// A function entry's text without the body `api.agli` shows for a
/// deprecated one: the last bracket group at depth 0, when it opens with
/// `{` and closes the text. Other entries are returned as they are.
fn without_body(text: &str) -> String {
    let head = text
        .lines()
        .map(str::trim_start)
        .find(|l| !l.starts_with("///") && !l.starts_with('@'))
        .unwrap_or_default();
    let callee = head.split('(').next().unwrap_or_default();
    let function = head.starts_with("fn ")
        || head.starts_with("pub fn ")
        || (head.starts_with(|c: char| c.is_ascii_uppercase())
            && callee.contains('.')
            && !callee.contains(' '));
    if !function {
        return text.to_string();
    }
    let body = text.trim_end();
    let mut depth = 0usize;
    // The opening of the group at depth 0 that is open or last closed.
    let mut last: Option<(usize, char)> = None;
    let mut closed_at = None;
    let mut chars = body.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => {
                // A string's brackets are text: skip to its closing quote.
                while let Some((_, s)) = chars.next() {
                    match s {
                        '\\' => {
                            chars.next();
                        }
                        '"' => break,
                        _ => {}
                    }
                }
            }
            '(' | '[' | '{' => {
                if depth == 0 {
                    last = Some((i, c));
                }
                depth += 1;
            }
            ')' | ']' | '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    closed_at = Some(i + c.len_utf8());
                }
            }
            _ => {}
        }
    }
    match last {
        Some((at, '{')) if depth == 0 && closed_at == Some(body.len()) => body
            .get(..at)
            .map_or_else(|| text.to_string(), |h| h.trim_end().to_string()),
        _ => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(text: &str) -> ApiFile {
        ApiFile {
            path: "src/api.agli".to_string(),
            text: text.to_string(),
        }
    }

    const BASE: &str = "module app\n\npub type Money = { cents: Int }\n\nMoney.usd(cents: Int) -> Money\n\nfn percent(self, pct: Int) -> Money\n\nimpl Show for Money\n\npub interface Shape {\n  fn area(self) -> Int\n\n  law pos(s: Self)\n}\n\npub fn price(sku: String)\n  -> Money\n  traps Todo\n";

    /// Design 167: the `wire` heading is no entry, and a wire entry never
    /// pairs with the opaque type's header of the same name.
    #[test]
    fn wire_entries_are_keyed_apart() {
        let text = "module app\n\npub opaque type Token\n\nwire\n\ntype Alpha =\n  | First\n\n/// Doc.\npub opaque type Token = {\n  /// Field.\n  secret: String,\n}\n";
        let (_, es) = entries(text);
        let keys: Vec<_> = es.iter().map(|e| e.key.as_str()).collect();
        assert_eq!(keys, ["Token", "wire Alpha", "wire Token"]);
        let token = es.last().map(|e| e.text.as_str());
        assert_eq!(
            token,
            Some("/// Doc.\npub opaque type Token = {\n  /// Field.\n  secret: String,\n}")
        );
    }

    #[test]
    fn entries_are_keyed_by_item() {
        let (module, es) = entries(BASE);
        assert_eq!(module, "app");
        let keys: Vec<_> = es.iter().map(|e| e.key.as_str()).collect();
        assert_eq!(
            keys,
            [
                "Money",
                "Money.usd",
                "Money.percent",
                "impl Show for Money",
                "Shape",
                "price"
            ]
        );
        assert!(es.iter().any(|e| e.text.contains("law pos")));
    }

    #[test]
    fn labels() {
        let same = classify(&[file(BASE)], &[file(BASE)]);
        assert_eq!(same, (Label::Patch, vec![]));
        let added = format!("{BASE}\npub fn zero() -> Money\n");
        assert_eq!(classify(&[file(BASE)], &[file(&added)]).0, Label::Minor);
        assert_eq!(classify(&[file(&added)], &[file(BASE)]).0, Label::Major);
        let deprecated = BASE.replace("pub fn price", "@deprecated(\"use cost\")\npub fn price");
        let (label, changes) = classify(&[file(BASE)], &[file(&deprecated)]);
        assert_eq!(label, Label::Minor);
        assert_eq!(
            changes.first().map(|c| c.kind),
            Some(ChangeKind::Deprecated)
        );
        let documented = BASE
            .replace("pub fn price", "/// Price of one item.\npub fn price")
            .replace("  fn area", "  /// Area.\n  fn area");
        let (label, changes) = classify(&[file(BASE)], &[file(&documented)]);
        assert_eq!((label, changes), (Label::Patch, vec![]));
        let (_, es) = entries(&documented);
        let keys: Vec<_> = es.iter().map(|e| e.key.as_str()).collect();
        assert!(keys.contains(&"price") && keys.contains(&"Shape"));
        assert!(es.iter().any(|e| e.text.starts_with("/// Price")));
        let changed = BASE.replace("traps Todo", "traps Assertion, Todo");
        assert_eq!(classify(&[file(BASE)], &[file(&changed)]).0, Label::Major);
    }

    #[test]
    fn a_deprecated_body_is_minor_and_removing_the_attribute_is_major() {
        let plain = "module app\n\npub fn lookup(sku: String) -> Int\n\nMoney.usd(cents: Int) -> Money\n\npub type Old = { n: Int }\n";
        let shown = "module app\n\n@deprecated\npub fn lookup(sku: String) -> Int {\n  price_of(sku, \"}\")\n}\n\n@deprecated\nMoney.usd(cents: Int) -> Money { Money(cents) }\n\npub type Old = { n: Int }\n";
        let (label, changes) = classify(&[file(plain)], &[file(shown)]);
        assert_eq!(label, Label::Minor);
        assert!(changes.iter().all(|c| c.kind == ChangeKind::Deprecated));
        assert_eq!(changes.len(), 2);
        let edited = shown.replace("price_of(sku, \"}\")", "cost(sku)");
        let (label, changes) = classify(&[file(shown)], &[file(&edited)]);
        assert_eq!(label, Label::Minor);
        assert_eq!(changes.len(), 1);
        let traps = shown.replace("-> Int {", "-> Int\n  traps Todo\n{");
        let (label, changes) = classify(&[file(shown)], &[file(&traps)]);
        assert_eq!(label, Label::Major);
        assert_eq!(changes.len(), 1);
        assert_eq!(classify(&[file(shown)], &[file(plain)]).0, Label::Major);
        // A deprecated type keeps its fields: changing them is major.
        let old_type = plain.replace("pub type Old", "@deprecated\npub type Old");
        let new_type = old_type.replace("{ n: Int }", "{ n: Int, m: Int }");
        assert_eq!(
            classify(&[file(&old_type)], &[file(&new_type)]).0,
            Label::Major
        );
    }

    /// Two entries with one key are both compared: a change to the second
    /// is major, not a patch (API-D6).
    #[test]
    fn entries_sharing_a_key_are_matched_in_order() {
        let two = "module app\n\npub fn f(a: Int) -> Int\n\npub fn f(a: Int) -> Int\n";
        let (_, es) = entries(two);
        assert_eq!(es.len(), 2);
        let changed = "module app\n\npub fn f(a: Int) -> Int\n\npub fn f(a: Int) -> String\n";
        let (label, changes) = classify(&[file(two)], &[file(changed)]);
        assert_eq!(label, Label::Major);
        assert_eq!(changes.len(), 1);
        assert_eq!(changes.first().map(|c| c.kind), Some(ChangeKind::Changed));
        let one = "module app\n\npub fn f(a: Int) -> Int\n";
        let (label, changes) = classify(&[file(two)], &[file(one)]);
        assert_eq!(label, Label::Major);
        assert_eq!(changes.first().map(|c| c.kind), Some(ChangeKind::Removed));
    }

    #[test]
    fn garbage_is_total() {
        for t in [
            "",
            "\n\n",
            "}\n",
            "module\n",
            "fn\n",
            "pub\n",
            "pub type\n",
            "\u{1F600}x\n",
            "///\n",
            "/// a\n\n/// b\nfn\n",
        ] {
            let _ = entries(t);
            let _ = classify(&[file(t)], &[file(BASE)]);
        }
    }
}
