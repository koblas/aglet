//! The hash of `Map` and `Set` and where it puts an entry (DOC-SPEC 13,
//! "Order in `Map` and `Set`"; design 962). Pure: no storage, no
//! allocation, no platform code. `agl-rt` and `agl-interp` (through
//! `#[path]`) compile this one file, so one seed gives one walk order in
//! `agl run` and `agl build`. The emitted `Hash` helpers do [`mix`] in line
//! (`Fn::mix` in `agl-llvm`).
//!
//! A table has 2^`log2` slots, none when `log2` is 0. Each slot in use has
//! the [`full`] hash of its key, and 0 is an empty slot. Entries are probed
//! linearly from their [`home`], and those of one run stand in the order of
//! (distance from home, hash), then of insertion.

/// The seed of every table made while a module constant is evaluated.
pub(crate) const CONST_SEED: u64 = 0xE703_7ED1_A0B4_28DB;

/// `log2` of the smallest table with slots.
const MIN_LOG2: u32 = 2;

const GOLDEN: u64 = 0x9E37_79B9_7F4A_7C15;

/// Adds the word `x` to the hash `h`: the halves of a 128-bit product, one
/// xored with the other.
#[inline]
pub(crate) fn mix(h: u64, x: u64) -> u64 {
    let m = u128::from(h ^ x) * u128::from(GOLDEN);
    (m >> 64) as u64 ^ m as u64
}

/// What a slot holds for a value whose hash under `seed` is `h`; never 0.
#[inline]
pub(crate) fn full(h: u64, seed: u64) -> u64 {
    mix(mix(seed, h), 0xD6E8_FEB8_6659_FD93).max(1)
}

/// The hash of a `String` or `Bytes`: its length, then its bytes eight at a
/// time, little-endian, padded with zeros.
pub(crate) fn text(b: &[u8], seed: u64) -> u64 {
    b.chunks(8).fold(mix(seed, b.len() as u64), |h, chunk| {
        let mut word = [0; 8];
        for (to, from) in word.iter_mut().zip(chunk) {
            *to = *from;
        }
        mix(h, u64::from_le_bytes(word))
    })
}

/// The hash of a `Map` or `Set` of `len` entries, `sum` the wrapping sum of
/// their [`full`] hashes, so it says nothing of their order.
pub(crate) fn unordered(len: usize, sum: u64, seed: u64) -> u64 {
    mix(mix(seed, len as u64), sum)
}

/// The seed of a test or a simulated program whose own seed is `seed`: the
/// first output of a SplitMix64 stream of its own.
pub(crate) fn sim_seed(seed: u64) -> u64 {
    let mut z = (seed ^ 0xA076_1D64_78BD_642F).wrapping_add(GOLDEN);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// The slots of a table.
#[inline]
pub(crate) fn slots(log2: u32) -> usize {
    if log2 == 0 { 0 } else { 1 << log2 }
}

/// `log2` of the table that takes one more entry than the `len` of a table
/// of `log2`: the same, or the next when that would be over 3/4 full.
#[inline]
pub(crate) fn room(len: usize, log2: u32) -> u32 {
    if (len + 1) * 4 > slots(log2) * 3 {
        (log2 + 1).max(MIN_LOG2)
    } else {
        log2
    }
}

/// `log2` of the table that a `pop` takes one of the `len` entries of a
/// table of `log2` from: the same, or when fewer than 1/8 of its slots are
/// in use the smallest at most 3/8 full. So [`pick`] finds one soon, and a
/// table that shrank takes many changes to shrink again or to grow.
#[inline]
pub(crate) fn fewer(len: usize, log2: u32) -> u32 {
    if len * 8 >= slots(log2) {
        return log2;
    }
    let mut to = MIN_LOG2;
    while len * 8 > slots(to) * 3 {
        to += 1;
    }
    to.min(log2)
}

/// A slot in use of a table of `log2` that has an entry: the one a `pop`
/// empties. It looks at slots a large fixed step apart, on from where
/// `looks`, how many this table's pops have looked at, says the last one
/// stopped. After as many misses as there are slots it tries each in turn.
#[inline]
pub(crate) fn pick(log2: u32, looks: &mut u32, at: impl Fn(usize) -> u64) -> usize {
    let mut i = 0;
    for _ in 0..slots(log2) {
        *looks = looks.wrapping_add(1);
        i = (u64::from(*looks).wrapping_mul(GOLDEN) >> (64 - log2)) as usize;
        if at(i) != 0 {
            return i;
        }
    }
    // The table has an entry, so this ends.
    while at(i) == 0 {
        i = after(i, log2);
    }
    i
}

/// The slot an entry of hash `x` goes to when it is free. It mixes in the
/// capacity: entries put into a smaller table in the order of a walk would
/// else all land in one run.
#[inline]
pub(crate) fn home(x: u64, log2: u32) -> usize {
    (x.rotate_left(7 * log2).wrapping_mul(GOLDEN) >> (64 - log2)) as usize
}

/// How far slot `i` is from the home of the hash `x` in it.
#[inline]
fn distance(i: usize, x: u64, log2: u32) -> usize {
    i.wrapping_sub(home(x, log2)) & (slots(log2) - 1)
}

/// The slot after slot `i`.
#[inline]
pub(crate) fn after(i: usize, log2: u32) -> usize {
    (i + 1) & (slots(log2) - 1)
}

/// The slot of the entry of hash `x` that `same` accepts, or where such an
/// entry goes. `at` gives the hash in a slot; `same` is asked only of slots
/// of hash `x`. In a table with no slots, `Err(0)`.
#[inline]
pub(crate) fn probe(
    log2: u32,
    x: u64,
    at: impl Fn(usize) -> u64,
    mut same: impl FnMut(usize) -> bool,
) -> Result<usize, usize> {
    if log2 == 0 {
        return Err(0);
    }
    let (mut i, mut d) = (home(x, log2), 0);
    // A quarter of the slots are empty, so this ends.
    loop {
        let r = at(i);
        if r == 0 {
            return Err(i);
        }
        if r == x {
            if same(i) {
                return Ok(i);
            }
        } else {
            let e = distance(i, r, log2);
            if e < d || (e == d && r > x) {
                return Err(i);
            }
        }
        i = after(i, log2);
        d += 1;
    }
}

/// The first empty slot from slot `i` on: the entries before it move up one
/// when an entry goes in at `i`.
#[inline]
pub(crate) fn gap(log2: u32, mut i: usize, at: impl Fn(usize) -> u64) -> usize {
    while at(i) != 0 {
        i = after(i, log2);
    }
    i
}

/// Whether the entry of hash `x` in slot `i` moves back one when the slot
/// before it empties: it is there and not at home.
#[inline]
pub(crate) fn moves_back(i: usize, x: u64, log2: u32) -> bool {
    x != 0 && home(x, log2) != i
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The words the design fixes, so a change of either back end's hash
    /// shows here.
    #[test]
    fn the_hash_is_the_designs() {
        assert_eq!(mix(0, 1), GOLDEN);
        // 2^63 times the constant: one bit of it in the low half.
        assert_eq!(mix(1 << 63, 0), (GOLDEN >> 1) ^ (GOLDEN << 63));
        assert_eq!(mix(7, 7), 0);
        assert_eq!(full(5, 9), mix(mix(9, 5), 0xD6E8_FEB8_6659_FD93));
        let word = u64::from_le_bytes(*b"eight ch");
        assert_eq!(text(b"", 3), mix(3, 0));
        assert_eq!(text(b"eight ch", 3), mix(mix(3, 8), word));
        assert_eq!(
            text(b"eight cha", 3),
            mix(mix(mix(3, 9), word), u64::from(b'a'))
        );
        assert_eq!(unordered(2, 11, 3), mix(mix(3, 2), 11));
    }

    #[test]
    fn a_full_hash_is_never_the_empty_slots() {
        // `mix(h, x)` is 0 when `h` is `x`: here, the last step's constant.
        let h = 0xD6E8_FEB8_6659_FD93_u64;
        let seed = (0..u64::MAX).find(|s| mix(*s, 0) != h);
        assert_ne!(full(0, seed.unwrap_or(0)), 0);
        assert_eq!(mix(h, h).max(1), 1);
    }

    #[test]
    fn the_seed_of_a_test_is_splitmix64s_first_output() {
        // `rand.rs`'s stream, whose first output from state 0 is known.
        assert_eq!(sim_seed(0xA076_1D64_78BD_642F), 0xE220_A839_7B1D_CDAF);
        assert_ne!(sim_seed(0), sim_seed(1));
    }

    #[test]
    fn text_that_differs_by_a_byte_or_the_length_hashes_apart() {
        for n in 0..40 {
            let (short, long) = (vec![0u8; n], vec![0u8; n + 1]);
            assert_ne!(text(&short, 1), text(&long, 1));
            for i in 0..n {
                let mut other = short.clone();
                other[i] = 1;
                assert_ne!(text(&short, 1), text(&other, 1));
            }
        }
    }

    #[test]
    fn a_table_is_at_most_three_quarters_full() {
        assert_eq!(room(0, 0), 2);
        assert_eq!([0, 1, 2, 3].map(|n| room(n, 2)), [2, 2, 2, 3]);
        assert_eq!([5, 6].map(|n| room(n, 3)), [3, 4]);
        assert_eq!([11, 12].map(|n| room(n, 4)), [4, 5]);
    }

    #[test]
    fn a_table_under_an_eighth_full_shrinks_to_at_most_three_eighths() {
        // 16 of 128 slots are an eighth; 15 are not, and 24 is 3/8 of 64.
        assert_eq!([15, 16, 17].map(|n| fewer(n, 7)), [6, 7, 7]);
        assert_eq!([12, 13].map(|n| fewer(n, 10)), [5, 6]);
        assert_eq!([1, 2].map(|n| fewer(n, 20)), [2, 3]);
        // Nothing is smaller than the smallest.
        assert_eq!([1, 2, 3].map(|n| fewer(n, 2)), [2, 2, 2]);
        for log2 in 2..24 {
            for len in 1..=slots(log2).min(4096) / 8 {
                let to = fewer(len, log2);
                assert!(to <= log2 && room(len, to) == to, "{len} of 2^{log2}");
                assert!(len * 8 >= slots(to) || to == MIN_LOG2);
            }
        }
    }

    #[test]
    fn a_pick_finds_the_one_entry_wherever_it_is() {
        for log2 in 2..10 {
            for only in 0..slots(log2) {
                // From far on too, where the count of looks begins again.
                for start in [0, 1, 77, u32::MAX - 5] {
                    let mut looks = start;
                    let at = |i| u64::from(i == only);
                    assert_eq!(pick(log2, &mut looks, at), only);
                    let n = looks.wrapping_sub(start) as usize;
                    assert!((1..=slots(log2)).contains(&n));
                }
            }
        }
    }

    /// The first looks of a table, which both back ends must share.
    #[test]
    fn a_full_table_is_picked_from_at_steps_of_the_golden_ratio() {
        let mut looks = 0;
        let got = [(); 6].map(|()| pick(4, &mut looks, |_| 1));
        assert_eq!((got, looks), ([9, 3, 13, 7, 1, 11], 6));
    }

    /// Whichever order three keys go in, each seed gives one order, and over
    /// the seeds each of the six comes about as often as the others.
    #[test]
    fn every_order_of_three_keys_comes_as_often() {
        fn walk(keys: [u64; 3], seed: u64) -> Vec<u64> {
            let mut t = [(0, 0); 4];
            for k in keys {
                let x = full(k, seed);
                let (Ok(p) | Err(p)) = probe(2, x, |i| t[i].0, |_| false);
                let mut j = gap(2, p, |i| t[i].0);
                while j != p {
                    let before = j.wrapping_sub(1) & 3;
                    t[j] = t[before];
                    j = before;
                }
                t[p] = (x, k);
            }
            t.iter().filter(|s| s.0 != 0).map(|s| s.1).collect()
        }
        let mut seen = std::collections::BTreeMap::new();
        for n in 0..12_000 {
            let seed = sim_seed(n);
            let order = walk([1, 2, 3], seed);
            assert_eq!(order, walk([3, 1, 2], seed));
            assert_eq!(order, walk([2, 3, 1], seed));
            *seen.entry(order).or_insert(0) += 1;
        }
        assert_eq!(seen.len(), 6);
        assert!(
            seen.values().all(|n| (1_800..2_200).contains(n)),
            "{seen:?}"
        );
    }
}
