//! The names closest to a misspelt one: what `name-member-unknown` lists
//! and offers as its review fix (DOC-SPEC 13, "Both halves of a pair";
//! decision NM-1), and the edit distance the manifest's table names use.

/// The most names [`closest`] gives.
const MAX: usize = 3;

/// The longest normalised name [`closest`] measures the edit distance of:
/// the table is quadratic, and a longer name is no typo of a short one.
const LONGEST: usize = 64;

/// Each test of a named pair beside its analogue in the other pair
/// (DOC-SPEC 13, "Both halves of a pair"; decision NM-5): `is_none` on a
/// `Result` means `is_err`, and `is_some` means `is_ok`.
const ANALOGUES: &[(&str, &str)] = &[("is_none", "is_err"), ("is_some", "is_ok")];

/// The names among `candidates` close to `name`, nearest first, ties by
/// name, at most three. Names compare lower-cased with `_` dropped. A
/// candidate is close when its optimal-string-alignment distance is at
/// most `max(1, n / 3)`, `n` the longer length; when one name is a prefix
/// of the other and the shorter has at least 3 characters; or when both
/// start with the same word followed by `_`. The pair analogue of `name`
/// is close and comes first (NM-5).
pub(crate) fn closest<'a>(
    name: &str,
    candidates: impl IntoIterator<Item = &'a str>,
) -> Vec<String> {
    let want = normalise(name);
    let lead = leading_word(name);
    let analogue = ANALOGUES.iter().find_map(|&(a, b)| {
        if name == a {
            Some(b)
        } else {
            (name == b).then_some(a)
        }
    });
    let mut found: Vec<(usize, &str)> = Vec::new();
    for c in candidates {
        if c == name || found.iter().any(|(_, f)| *f == c) {
            continue;
        }
        if analogue == Some(c) {
            found.push((0, c));
            continue;
        }
        let have = normalise(c);
        let n = want.len().max(have.len());
        let short = want.len().min(have.len());
        // Past `LONGEST` the quadratic table is not built: only the
        // linear rules below can make the name close, ranked by length.
        let near = if n <= LONGEST {
            let d = distance(&want, &have, true);
            (d <= (n / 3).max(1), d)
        } else {
            (false, n - short)
        };
        let prefix =
            short >= 3 && (want.starts_with(have.as_slice()) || have.starts_with(want.as_slice()));
        let same_word = lead.is_some() && lead == leading_word(c);
        let (close, d) = near;
        if close || prefix || same_word {
            // Past the analogue's 0: a candidate as near ranks after it.
            found.push((d + 1, c));
        }
    }
    found.sort_unstable();
    found
        .into_iter()
        .take(MAX)
        .map(|(_, c)| c.to_string())
        .collect()
}

/// `name` lower-cased, its `_` dropped.
fn normalise(name: &str) -> Vec<char> {
    name.chars()
        .filter(|&c| c != '_')
        .flat_map(char::to_lowercase)
        .collect()
}

/// The word before `name`'s first `_`, lower-cased, when it has one.
fn leading_word(name: &str) -> Option<String> {
    let (word, _) = name.split_once('_')?;
    (!word.is_empty()).then(|| word.to_lowercase())
}

/// The Levenshtein distance between `a` and `b`, by characters:
/// insertions, deletions and substitutions, each costing 1.
pub(crate) fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    distance(&a, &b, false)
}

/// The edit distance between `a` and `b`: insertions, deletions and
/// substitutions, each costing 1, and with `swaps` the swap of two
/// adjacent characters too (optimal string alignment). Time is
/// `a.len() * b.len()`: callers bound the lengths.
fn distance(a: &[char], b: &[char], swaps: bool) -> usize {
    let w = b.len() + 1;
    // Rows `i - 2`, `i - 1` and `i` of the table, each `w` wide.
    let mut rows = vec![0usize; 3 * w];
    let at = |rows: &[usize], r: usize, j: usize| {
        rows.get((r % 3) * w + j).copied().unwrap_or(usize::MAX / 2)
    };
    for (j, slot) in rows.iter_mut().take(w).enumerate() {
        *slot = j;
    }
    for i in 1..=a.len() {
        if let Some(first) = rows.get_mut((i % 3) * w) {
            *first = i;
        }
        for j in 1..=b.len() {
            let ca = a.get(i - 1);
            let cb = b.get(j - 1);
            let cost = usize::from(ca != cb);
            let mut best = (at(&rows, i - 1, j) + 1)
                .min(at(&rows, i, j - 1) + 1)
                .min(at(&rows, i - 1, j - 1) + cost);
            if swaps && i > 1 && j > 1 && ca == b.get(j - 2) && a.get(i - 2) == cb {
                best = best.min(at(&rows, i - 2, j - 2) + 1);
            }
            if let Some(slot) = rows.get_mut((i % 3) * w + j) {
                *slot = best;
            }
        }
    }
    at(&rows, a.len(), b.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(a: &str, b: &str) -> usize {
        distance(&normalise(a), &normalise(b), true)
    }

    #[test]
    fn levenshtein_counts_single_character_edits() {
        assert_eq!(levenshtein("", ""), 0);
        assert_eq!(levenshtein("", "abc"), 3);
        assert_eq!(levenshtein("abc", ""), 3);
        // No swaps: two substitutions.
        assert_eq!(levenshtein("foriegn", "foreign"), 2);
        assert_eq!(levenshtein("pakage", "package"), 1);
        assert_eq!(levenshtein("kitten", "sitting"), 3);
        assert_eq!(levenshtein("grants", "grants"), 0);
    }

    #[test]
    fn a_long_name_is_close_only_by_the_linear_rules() {
        let long = |c: char, n: usize| std::iter::repeat_n(c, n).collect::<String>();
        let a = format!("{}x", long('a', 100));
        let b = format!("{}y", long('a', 100));
        assert!(closest(&a, [b.as_str()]).is_empty());
        let short = long('b', 100);
        let longer = long('b', 101);
        assert_eq!(
            closest(&short, [longer.as_str()]),
            std::slice::from_ref(&longer)
        );
        let big = long('c', 100_000);
        let other = long('d', 100_000);
        assert!(closest(&big, [other.as_str()]).is_empty());
    }

    #[test]
    fn distance_counts_edits_and_adjacent_swaps() {
        assert_eq!(d("", ""), 0);
        assert_eq!(d("", "abc"), 3);
        assert_eq!(d("abc", ""), 3);
        assert_eq!(d("kitten", "sitting"), 3);
        assert_eq!(d("lable", "label"), 1);
        assert_eq!(d("nmae", "name"), 1);
        assert_eq!(d("form", "from"), 1);
        // Optimal string alignment edits no substring twice.
        assert_eq!(d("ca", "abc"), 3);
    }

    #[test]
    fn case_and_underscores_do_not_count() {
        assert_eq!(closest("isEmpty", ["is_empty", "len"]), ["is_empty"]);
    }

    #[test]
    fn a_short_name_takes_one_edit() {
        assert_eq!(closest("lenn", ["len", "seq"]), ["len"]);
        assert_eq!(closest("ab", ["ba", "xy"]), ["ba"]);
        assert!(closest("frobnicate", ["len", "map", "filter"]).is_empty());
    }

    #[test]
    fn a_prefix_of_three_characters_is_close() {
        assert_eq!(closest("lenght", ["len", "lines"]), ["len"]);
        assert!(closest("le", ["length"]).is_empty());
    }

    #[test]
    fn the_same_leading_word_is_close() {
        assert_eq!(
            closest("is_err", ["is_some", "is_none", "or"]),
            ["is_none", "is_some"]
        );
        assert_eq!(closest("to_list", ["to_string", "seq"]), ["to_string"]);
        assert!(closest("_abc", ["_xyz"]).is_empty());
    }

    #[test]
    fn nearest_first_ties_by_name_at_most_three() {
        let near = closest("coun", ["counted", "county", "counts", "count"]);
        assert_eq!(near, ["count", "counts", "county"]);
    }

    #[test]
    fn a_pair_analogue_ranks_first() {
        // By distance alone `is_ok` is nearer `is_none` than `is_err` is.
        assert_eq!(d("is_none", "is_ok"), 3);
        assert_eq!(d("is_none", "is_err"), 4);
        let result = ["and_then", "is_err", "is_ok", "map", "ok", "or"];
        assert_eq!(closest("is_none", result), ["is_err", "is_ok"]);
        assert_eq!(closest("is_some", result), ["is_ok", "is_err"]);
        let option = ["and_then", "is_none", "is_some", "map", "ok_or", "or"];
        assert_eq!(closest("is_err", option), ["is_none", "is_some"]);
        assert_eq!(closest("is_ok", option), ["is_some", "is_none"]);
    }

    #[test]
    fn an_analogue_the_type_lacks_is_not_offered() {
        assert!(closest("is_none", ["map", "len"]).is_empty());
    }
}
