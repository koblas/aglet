//! Holds `docs/language/keywords.md` to the rule that every keyword has
//! descriptive documentation. The words come from the crate: every
//! [`Keyword`], every contextual word ([`CONTEXTUAL`]) and every attribute
//! name ([`KNOWN`]).
//!
//! A word's section is a heading that ends in `{ #kw-<word> }`, up to the
//! next heading. The page fails when
//!
//! - a word has no section, or two;
//! - a `kw-` anchor names something that is not a word;
//! - a section's heading does not show its word in backticks (`@word` for an
//!   attribute);
//! - a section has fewer than [`MIN_PROSE_WORDS`] words of prose outside its
//!   fences and directives, or no fenced AGL example (`title="AGL…"`);
//! - a section links no other page (a link whose target has `.md`).
//!
//! Whether the examples compile and print what the page shows is
//! `docs_output.rs` in `agl`; this test only says that the description is
//! there.

// reason: a test harness; a failed read should stop the test.
#![allow(clippy::panic, clippy::expect_used)]

use agl_syntax::Keyword;
use agl_syntax::attrs::KNOWN;
use agl_syntax::token::CONTEXTUAL;
use std::collections::BTreeMap;
use std::path::Path;

const PAGE: &str = "docs/language/keywords.md";

/// The fewest words of prose a section may have: enough for what the word
/// does, where it appears and what it is not.
const MIN_PROSE_WORDS: usize = 40;

/// One word the page must describe, and how its heading shows it.
struct Word {
    text: &'static str,
    shown: String,
}

/// Every keyword, contextual word and attribute name.
fn words() -> Vec<Word> {
    let plain = Keyword::ALL
        .iter()
        .map(|k| k.as_str())
        .chain(CONTEXTUAL)
        .map(|text| Word {
            text,
            shown: format!("`{text}`"),
        });
    let attributes = KNOWN.into_iter().map(|text| Word {
        text,
        shown: format!("`@{text}`"),
    });
    plain.chain(attributes).collect()
}

/// One `kw-` section: its heading line and what the body holds.
#[derive(Default)]
struct Section {
    line: usize,
    heading: String,
    prose_words: usize,
    examples: usize,
    links_out: usize,
}

/// The anchor a heading line ends in, when it is `{ #kw-<word> }`.
fn anchor(heading: &str) -> Option<&str> {
    let (_, attrs) = heading.trim_end().strip_suffix('}')?.rsplit_once('{')?;
    attrs
        .split_whitespace()
        .find_map(|a| a.strip_prefix("#kw-"))
}

/// The number of links in `line` to another page: `](target)` where the
/// target names a `.md` file.
fn links_out(line: &str) -> usize {
    line.split("](")
        .skip(1)
        .filter(|rest| {
            let target = rest.split(')').next().unwrap_or("");
            let file = target.split('#').next().unwrap_or("");
            file.ends_with(".md") && !file.contains("://")
        })
        .count()
}

/// The `kw-` sections of `page`, by anchor word, with a message for each
/// anchor that is used twice.
fn sections(page: &str) -> (BTreeMap<String, Section>, Vec<String>) {
    let mut found: BTreeMap<String, Section> = BTreeMap::new();
    let mut errors = Vec::new();
    let mut current: Option<String> = None;
    let mut in_fence = false;
    let mut in_comment = false;
    for (n, raw) in page.lines().enumerate() {
        let line = raw.trim();
        if in_fence {
            in_fence = !line.starts_with("```");
            continue;
        }
        if in_comment {
            in_comment = !line.ends_with("-->");
            continue;
        }
        if line.starts_with('#') {
            current = anchor(line).map(str::to_string);
            if let Some(word) = &current {
                let section = Section {
                    line: n + 1,
                    heading: line.to_string(),
                    ..Section::default()
                };
                if let Some(first) = found.insert(word.clone(), section) {
                    errors.push(format!(
                        "line {}: `kw-{word}` is already the anchor of line {}",
                        n + 1,
                        first.line
                    ));
                }
            }
            continue;
        }
        let section = current.as_ref().and_then(|word| found.get_mut(word));
        if line.starts_with("```") {
            in_fence = true;
            if line.starts_with("```rust")
                && line.contains("title=\"AGL")
                && let Some(s) = section
            {
                s.examples += 1;
            }
        } else if line.starts_with("<!--") {
            in_comment = !line.ends_with("-->");
        } else if let Some(s) = section {
            s.prose_words += line.split_whitespace().count();
            s.links_out += links_out(line);
        }
    }
    (found, errors)
}

/// What is wrong with `page` as the description of `words`, one message per
/// finding. Empty when every word is described.
fn check(page: &str, words: &[Word]) -> Vec<String> {
    let (found, mut errors) = sections(page);
    for word in words {
        let Some(section) = found.get(word.text) else {
            errors.push(format!(
                "{} has no section: add a heading that ends in `{{ #kw-{} }}`",
                word.shown, word.text
            ));
            continue;
        };
        let at = format!("line {}, `kw-{}`", section.line, word.text);
        if !section.heading.contains(&word.shown) {
            errors.push(format!("{at}: the heading does not show {}", word.shown));
        }
        if section.prose_words < MIN_PROSE_WORDS {
            errors.push(format!(
                "{at}: {} words of prose, and a description has at least {MIN_PROSE_WORDS}",
                section.prose_words
            ));
        }
        if section.examples == 0 {
            errors.push(format!("{at}: no fenced example titled `AGL`"));
        }
        if section.links_out == 0 {
            errors.push(format!(
                "{at}: no link to the page that covers the word in full"
            ));
        }
    }
    for (anchor, section) in &found {
        if !words.iter().any(|w| w.text == anchor) {
            errors.push(format!(
                "line {}: `kw-{anchor}` is not a keyword, a contextual word or an attribute",
                section.line
            ));
        }
    }
    errors
}

#[test]
fn every_keyword_is_described() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let page = std::fs::read_to_string(root.join(PAGE)).expect("read the keywords page");
    let errors = check(&page, &words());
    assert!(
        errors.is_empty(),
        "{PAGE}: {} findings\n{}",
        errors.len(),
        errors.join("\n")
    );
}

#[test]
fn the_word_list_is_the_crates() {
    let words = words();
    assert_eq!(
        words.len(),
        Keyword::ALL.len() + CONTEXTUAL.len() + KNOWN.len()
    );
    for expected in ["select", "Self", "self", "matching"] {
        assert!(words.iter().any(|w| w.text == expected), "{expected}");
    }
    assert!(words.iter().any(|w| w.shown == "`@budget`"));
}

/// A section for `word` that passes every check.
fn full(word: &str) -> String {
    let prose = "word ".repeat(MIN_PROSE_WORDS);
    format!(
        "### `{word}` {{ #kw-{word} }}\n\n{prose}\n\n```rust title=\"AGL\"\nmodule app\n```\n\n\
         In full: [Bindings](bindings.md).\n\n"
    )
}

fn two_words() -> Vec<Word> {
    ["let", "var"]
        .into_iter()
        .map(|text| Word {
            text,
            shown: format!("`{text}`"),
        })
        .collect()
}

#[test]
fn a_full_page_passes() {
    let page = format!("# Keywords\n\n{}{}", full("let"), full("var"));
    assert_eq!(check(&page, &two_words()), Vec::<String>::new());
}

#[test]
fn a_missing_word_is_reported() {
    let errors = check(&full("let"), &two_words());
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("`var` has no section"), "{errors:?}");
}

#[test]
fn a_stray_anchor_is_reported() {
    let page = format!("{}{}{}", full("let"), full("var"), full("const"));
    let errors = check(&page, &two_words());
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(
        errors[0].contains("`kw-const` is not a keyword"),
        "{errors:?}"
    );
}

#[test]
fn a_repeated_anchor_is_reported() {
    let page = format!("{}{}{}", full("let"), full("var"), full("let"));
    let errors = check(&page, &two_words());
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("already the anchor"), "{errors:?}");
}

#[test]
fn a_thin_section_is_reported() {
    // A passing mention: a few words, a link, and prose hidden in a fence
    // or a directive does not count.
    let thin = "### `var` { #kw-var }\n\nSee [Bindings](bindings.md).\n\n\
                <!-- agl: run check -->\n```text\nmany words that are output and not prose\n```\n\n";
    let errors = check(&format!("{}{thin}", full("let")), &two_words());
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert!(errors[0].contains("2 words of prose"), "{errors:?}");
    assert!(errors[1].contains("no fenced example"), "{errors:?}");
}

#[test]
fn a_section_with_no_way_out_is_reported() {
    // A link inside the page, and one to another site, are not the feature page.
    let inward = full("var").replace(
        "[Bindings](bindings.md)",
        "[`let`](#kw-let) and [the specification](https://example.org/spec.md)",
    );
    let errors = check(&format!("{}{inward}", full("let")), &two_words());
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("no link to the page"), "{errors:?}");
}

#[test]
fn a_heading_that_hides_its_word_is_reported() {
    let page = format!(
        "{}{}",
        full("let"),
        full("var").replace("`var`", "Variables")
    );
    let errors = check(&page, &two_words());
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("does not show `var`"), "{errors:?}");
}

#[test]
fn a_section_ends_at_the_next_heading() {
    // The prose under a later heading is not the keyword's.
    let page = format!(
        "### `let` {{ #kw-let }}\n\nShort.\n\n## Attributes\n\n{}\n{}",
        "word ".repeat(MIN_PROSE_WORDS),
        full("var")
    );
    let errors = check(&page, &two_words());
    assert!(
        errors.iter().any(|e| e.contains("1 words of prose")),
        "{errors:?}"
    );
}
