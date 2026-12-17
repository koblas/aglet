//! `matching` patterns in a compiled program (DOC-SPEC 12; design 814,
//! BK-86): the checker's Thompson NFA, flattened by the backend into a
//! table, run by the same simulation as `agl-ir`'s `Pattern::run`, so a
//! match takes time linear in the program times the text's scalars.
//!
//! The table is little-endian `i32` words: the instruction count, then
//! each instruction as `(op, a, b)`, then the classes. A class is
//! `(negated, n, lo0, hi0, …, lo(n-1), hi(n-1))`, its ranges sorted and
//! disjoint; a `Class` instruction's `a` is the word its class starts at.
//! The ops, which `agl-llvm`'s `emit/json.rs` `pattern_table` writes
//! under the same names:
//!
//! | op | name | `a` | `b` |
//! | --- | --- | --- | --- |
//! | 0 | `OP_CHAR` | the scalar read | 0 |
//! | 1 | `OP_ANY` | 0 | 0 |
//! | 2 | `OP_CLASS` | word its class starts at | 0 |
//! | 3 | `OP_SPLIT` | first offset from `pc` | second offset |
//! | 4 | `OP_JMP` | offset from `pc` | 0 |
//! | 5 | `OP_MATCH` | 0 | 0 |

use crate::grow::Grow;

/// Reads scalar `a`.
pub(crate) const OP_CHAR: i32 = 0;
/// Reads any scalar.
pub(crate) const OP_ANY: i32 = 1;
/// Reads a scalar of the class at word `a`.
pub(crate) const OP_CLASS: i32 = 2;
/// Continues at `pc + a` and `pc + b`.
pub(crate) const OP_SPLIT: i32 = 3;
/// Continues at `pc + a`.
pub(crate) const OP_JMP: i32 = 4;
/// The text matched when reached after its last scalar.
pub(crate) const OP_MATCH: i32 = 5;

/// A table of words.
struct Table<'a>(&'a [u8]);

impl Table<'_> {
    /// Word `i`, or -1 past the end.
    fn word(&self, i: usize) -> i32 {
        let at = i.saturating_mul(4);
        match self.0.get(at..at.saturating_add(4)) {
            Some(&[a, b, c, d]) => i32::from_le_bytes([a, b, c, d]),
            _ => -1,
        }
    }

    fn len(&self) -> usize {
        usize::try_from(self.word(0)).unwrap_or(0)
    }

    /// Instruction `pc`: `(op, a, b)`.
    fn inst(&self, pc: usize) -> (i32, i32, i32) {
        let at = pc.saturating_mul(3).saturating_add(1);
        (
            self.word(at),
            self.word(at.saturating_add(1)),
            self.word(at.saturating_add(2)),
        )
    }

    /// Whether the class at word `at` holds `c`.
    fn class_has(&self, at: i32, c: u32) -> bool {
        let Ok(at) = usize::try_from(at) else {
            return false;
        };
        // 1, not any non-zero word: a word past the end (-1) negates nothing.
        let negated = self.word(at) == 1;
        let n = usize::try_from(self.word(at.saturating_add(1))).unwrap_or(0);
        let inside = (0..n).any(|i| {
            let r = at.saturating_add(2).saturating_add(i.saturating_mul(2));
            let (lo, hi) = (self.word(r), self.word(r.saturating_add(1)));
            u32::try_from(lo).is_ok_and(|lo| lo <= c) && u32::try_from(hi).is_ok_and(|hi| c <= hi)
        });
        inside != negated
    }

    /// Whether instruction `pc` reads `c`.
    fn steps(&self, pc: usize, c: char) -> bool {
        let (op, a, _) = self.inst(pc);
        match op {
            OP_CHAR => u32::try_from(a).is_ok_and(|a| a == u32::from(c)),
            OP_ANY => true,
            OP_CLASS => self.class_has(a, u32::from(c)),
            _ => false,
        }
    }
}

/// The state lists of one match. `seen[pc]` is the stamp of the step
/// that last added `pc`; 0 is never one.
struct Scratch {
    seen: Grow<u64>,
    now: Grow<u32>,
    next: Grow<u32>,
    work: Grow<u32>,
}

impl Scratch {
    fn free(&mut self) {
        self.seen.free();
        self.now.free();
        self.next.free();
        self.work.free();
    }
}

/// Adds `pc` and every instruction reachable from it without reading a
/// scalar to `list`, each once per `stamp`.
fn add(
    t: &Table,
    list: &mut Grow<u32>,
    seen: &mut Grow<u64>,
    stamp: u64,
    pc: u32,
    work: &mut Grow<u32>,
) {
    work.push(pc);
    while let Some(pc) = work.pop() {
        let Some(slot) = seen.as_mut_slice().get_mut(pc as usize) else {
            continue;
        };
        if *slot == stamp {
            continue;
        }
        *slot = stamp;
        let to = |o: i32| pc.checked_add_signed(o);
        match t.inst(pc as usize) {
            (OP_SPLIT, a, b) => {
                if let Some(b) = to(b) {
                    work.push(b);
                }
                if let Some(a) = to(a) {
                    work.push(a);
                }
            }
            (OP_JMP, a, _) => {
                if let Some(a) = to(a) {
                    work.push(a);
                }
            }
            _ => list.push(pc),
        }
    }
}

/// Whether the pattern in `table` matches the whole of `text`.
pub(crate) fn matches(table: &[u8], text: &str) -> bool {
    let t = Table(table);
    let n = t.len();
    let mut s = Scratch {
        seen: Grow::new(),
        now: Grow::new(),
        next: Grow::new(),
        work: Grow::new(),
    };
    for _ in 0..n {
        s.seen.push(0);
    }
    let Scratch {
        seen,
        now,
        next,
        work,
    } = &mut s;
    add(&t, now, seen, 1, 0, work);
    let mut stamp = 1u64;
    for c in text.chars() {
        if now.len() == 0 {
            break;
        }
        stamp += 1;
        next.truncate(0);
        for i in 0..now.len() {
            let Some(&pc) = now.as_slice().get(i) else {
                break;
            };
            if t.steps(pc as usize, c) {
                add(&t, next, seen, stamp, pc.saturating_add(1), work);
            }
        }
        core::mem::swap(now, next);
    }
    let hit = now
        .as_slice()
        .iter()
        .any(|&pc| t.inst(pc as usize).0 == OP_MATCH);
    s.free();
    hit
}

/// Whether the `matching` pattern whose table is the `n` bytes at `p`
/// matches the whole of string `s`.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_pattern_match(p: *const u8, n: i64, s: *const crate::Str) -> bool {
    // SAFETY: the emitted code passes the `n` bytes of a constant table.
    let table = unsafe { core::slice::from_raw_parts(p, n.max(0) as usize) };
    core::str::from_utf8(crate::sys::bytes(s)).is_ok_and(|text| matches(table, text))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A table of `insts`, then `classes` as `(negated, ranges)`, each
    /// `Class` instruction's `a` the index of its class.
    fn table(insts: &[(i32, i32, i32)], classes: &[(bool, &[(char, char)])]) -> Vec<u8> {
        let mut words = vec![insts.len() as i32];
        let mut starts = Vec::new();
        let mut at = 1 + 3 * insts.len();
        for (_, rs) in classes {
            starts.push(at as i32);
            at += 2 + 2 * rs.len();
        }
        for &(op, a, b) in insts {
            let a = if op == OP_CLASS {
                starts[a as usize]
            } else {
                a
            };
            words.extend([op, a, b]);
        }
        for (neg, rs) in classes {
            words.extend([i32::from(*neg), rs.len() as i32]);
            for &(lo, hi) in *rs {
                words.extend([lo as i32, hi as i32]);
            }
        }
        words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    #[test]
    fn alternatives_match_the_whole_text() {
        // a|bc
        let t = table(
            &[
                (OP_SPLIT, 1, 3),
                (OP_CHAR, 'a' as i32, 0),
                (OP_JMP, 3, 0),
                (OP_CHAR, 'b' as i32, 0),
                (OP_CHAR, 'c' as i32, 0),
                (OP_MATCH, 0, 0),
            ],
            &[],
        );
        assert!(matches(&t, "a"));
        assert!(matches(&t, "bc"));
        assert!(!matches(&t, "ab"));
        assert!(!matches(&t, "b"));
        assert!(!matches(&t, ""));
    }

    #[test]
    fn classes_and_repeats_read_scalars_not_bytes() {
        // [^ ]*  then  [α-γ]
        let t = table(
            &[
                (OP_SPLIT, 1, 3),
                (OP_CLASS, 0, 0),
                (OP_JMP, -2, 0),
                (OP_CLASS, 1, 0),
                (OP_MATCH, 0, 0),
            ],
            &[(true, &[(' ', ' ')]), (false, &[('α', 'γ')])],
        );
        assert!(matches(&t, "xyβ"));
        assert!(matches(&t, "γ"));
        assert!(!matches(&t, "x yβ"));
        assert!(!matches(&t, "xyδ"));
    }

    #[test]
    fn a_text_that_outruns_every_state_stops_early() {
        // a|bc: after "a" only Match is left, and it reads nothing.
        let t = table(
            &[
                (OP_SPLIT, 1, 3),
                (OP_CHAR, 'a' as i32, 0),
                (OP_JMP, 3, 0),
                (OP_CHAR, 'b' as i32, 0),
                (OP_CHAR, 'c' as i32, 0),
                (OP_MATCH, 0, 0),
            ],
            &[],
        );
        assert!(!matches(&t, "abc"));
        assert!(!matches(&t, "xyz"));
    }

    #[test]
    fn a_malformed_table_matches_nothing_and_does_not_panic() {
        // [a-c] then Match, cut at every byte: a missing word reads as -1,
        // which is no op, no scalar, no count and no negation, so nothing
        // matches.
        let t = table(
            &[(OP_CLASS, 0, 0), (OP_MATCH, 0, 0)],
            &[(false, &[('a', 'c')])],
        );
        assert!(matches(&t, "b"));
        for cut in 0..t.len() {
            for text in ["", "b", "bb"] {
                assert!(!matches(&t[..cut], text), "cut {cut} on {text:?}");
            }
        }
        // Offsets and scalars out of range.
        let wild = table(&[(OP_SPLIT, -9, 99), (OP_JMP, i32::MIN, 0)], &[]);
        assert!(!matches(&wild, "a"));
        let bad_char = table(&[(OP_CHAR, -1, 0), (OP_MATCH, 0, 0)], &[]);
        assert!(!matches(&bad_char, "a"));
    }

    #[test]
    fn an_empty_program_matches_only_the_empty_text() {
        let t = table(&[(OP_MATCH, 0, 0)], &[]);
        assert!(matches(&t, ""));
        assert!(!matches(&t, "a"));
    }
}
