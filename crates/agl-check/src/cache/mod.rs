//! What one run of the checker keeps for the next (design 927): which
//! texts are in canonical form, and each file's type-pass results. Only
//! results of files with nothing to report are kept, so a run that reuses
//! them reports what a run from scratch does.
//!
//! The bytes are a magic number, the build of the checker that wrote them,
//! the entries, and a checksum of all of it. This module does no I/O.

pub(crate) mod codec;
mod key;

use crate::Unit;
use crate::types::{Env, FileTypes};
use codec::{get_bytes, get_count};
use key::{Digest, Places};
use std::collections::HashMap;

const MAGIC: &[u8] = b"AGLKEPT1";
/// Which build of the checker this is: see `build.rs`.
const BUILD: &[u8] = env!("AGL_CHECK_BUILD_ID").as_bytes();
const DIGEST: usize = size_of::<u128>();

/// The kept results of earlier runs.
#[derive(Debug, Default)]
pub struct Cache {
    /// The texts in canonical form, by digest, and whether a run since
    /// [`Cache::read`] had a file of that text.
    formats: HashMap<u128, bool>,
    types: HashMap<u128, Entry>,
    /// Something was added, replaced or found bad.
    changed: bool,
    /// The root's run did not reach the type pass, so an entry it did not
    /// ask for may still be wanted.
    cut_short: bool,
    typed: usize,
    formatted: usize,
}

/// One file's type-pass results.
#[derive(Debug)]
struct Entry {
    /// The pass judged `format` spellings and found none.
    format: bool,
    bytes: Vec<u8>,
    /// A run since [`Cache::read`] asked for it.
    used: bool,
    /// The bytes [`Cache::read`] was given had one under its key.
    old: bool,
}

impl Cache {
    /// The cache `bytes` holds; an empty one when they are not a whole
    /// cache this build of the checker wrote.
    pub fn read(bytes: &[u8]) -> Cache {
        Cache::whole(bytes).unwrap_or_default()
    }

    fn whole(bytes: &[u8]) -> Option<Cache> {
        let (held, sum) = bytes.split_at_checked(bytes.len().checked_sub(DIGEST)?)?;
        let mut rest = held.strip_prefix(MAGIC)?.strip_prefix(BUILD)?;
        if get_digest(&mut { sum })? != checksum(held) {
            return None;
        }
        let rest = &mut rest;
        let mut cache = Cache::default();
        for _ in 0..get_count(rest)? {
            cache.formats.insert(get_digest(rest)?, false);
        }
        for _ in 0..get_count(rest)? {
            let key = get_digest(rest)?;
            let format = match get_bytes(rest, 1)? {
                [0] => false,
                [1] => true,
                _ => return None,
            };
            let len = get_count(rest)?;
            let entry = Entry {
                format,
                bytes: get_bytes(rest, len)?.to_vec(),
                used: false,
                old: true,
            };
            cache.types.insert(key, entry);
        }
        rest.is_empty().then_some(cache)
    }

    /// The bytes to keep, or `None` when nothing changed since [`Cache::read`].
    /// Leaves out what the runs since then had no use for. When the root's
    /// run was [cut short](Cache::cut_short), what it would have used is not
    /// known: the types kept are then those that were there, and no more, so
    /// that they do not pile up.
    pub fn write(&self) -> Option<Vec<u8>> {
        let mut formats: Vec<u128> = (self.formats.iter())
            .filter_map(|(&k, &used)| used.then_some(k))
            .collect();
        let mut types: Vec<(u128, &Entry)> = (self.types.iter())
            .filter(|(_, e)| if self.cut_short { e.old } else { e.used })
            .map(|(&k, e)| (k, e))
            .collect();
        if !self.changed && formats.len() == self.formats.len() && types.len() == self.types.len() {
            return None;
        }
        formats.sort_unstable();
        types.sort_unstable_by_key(|&(k, _)| k);
        let mut out = [MAGIC, BUILD].concat();
        codec::put_num(&mut out, formats.len() as u64);
        for k in formats {
            out.extend(k.to_le_bytes());
        }
        codec::put_num(&mut out, types.len() as u64);
        for (k, e) in types {
            out.extend(k.to_le_bytes());
            out.push(u8::from(e.format));
            codec::put_num(&mut out, e.bytes.len() as u64);
            out.extend(&e.bytes);
        }
        let sum = checksum(&out);
        out.extend(sum.to_le_bytes());
        Some(out)
    }

    /// How many files the runs with this cache typed.
    pub fn typed(&self) -> usize {
        self.typed
    }

    /// How many files the runs with this cache judged the format of.
    pub fn formatted(&self) -> usize {
        self.formatted
    }

    /// Whether `text`, of a file of the run, is known to be in canonical
    /// form. Every run asks this of every file that parses, one that does
    /// not judge format too, so that what it keeps stays.
    pub(crate) fn is_canonical(&mut self, text: &str) -> bool {
        match self.formats.get_mut(&key::text(text)) {
            Some(used) => {
                *used = true;
                true
            }
            None => false,
        }
    }

    /// Notes that the format of `text` was judged, and whether nothing was
    /// found.
    pub(crate) fn judged(&mut self, text: &str, canonical: bool) {
        self.formatted += 1;
        if canonical {
            self.formats.insert(key::text(text), true);
            self.changed = true;
        }
    }

    /// Notes a run of the root package that ended before the type pass.
    pub(crate) fn cut_short(&mut self) {
        self.cut_short = true;
    }
}

fn checksum(bytes: &[u8]) -> u128 {
    let mut d = Digest::new(key::CHECKSUM);
    d.bytes(bytes);
    d.finish()
}

fn get_digest(bytes: &mut &[u8]) -> Option<u128> {
    let bytes = get_bytes(bytes, DIGEST)?;
    Some(u128::from_le_bytes(bytes.try_into().ok()?))
}

/// A cache as the type pass of one program uses it.
pub(crate) struct TypePass<'a> {
    cache: &'a mut Cache,
    places: Places<'a>,
    header: u128,
    /// The pass judges `format` spellings.
    format: bool,
}

impl<'a> TypePass<'a> {
    /// `env` as the declaration passes left it, just before the first file
    /// is typed; `manifest` is the checked package's text.
    pub(crate) fn new(
        cache: &'a mut Cache,
        manifest: &str,
        env: &Env<'_>,
        units: &'a [Unit],
    ) -> Self {
        let places = Places::new(units);
        TypePass {
            cache,
            header: key::header(manifest, env, &places),
            format: env.format,
            places,
        }
    }

    /// The key of unit `unit`, of text `text`.
    pub(crate) fn key(&self, unit: usize, text: &str) -> u128 {
        key::types(self.header, unit, key::text(text))
    }

    /// The results kept under `key` that stand for this pass's.
    pub(crate) fn kept(&mut self, key: u128) -> Option<FileTypes> {
        let entry = self.cache.types.get_mut(&key)?;
        entry.used = true;
        if self.format && !entry.format {
            return None;
        }
        let typed = codec::read(&entry.bytes, &self.places);
        if typed.is_none() {
            self.cache.types.remove(&key);
            self.cache.changed = true;
        }
        typed
    }

    /// Notes that the unit of `key` was typed, and keeps `typed`, its
    /// results when neither the pass nor an earlier one reported anything
    /// in it.
    pub(crate) fn typed(&mut self, key: u128, typed: Option<&FileTypes>) {
        self.cache.typed += 1;
        if let Some(bytes) = typed.and_then(|t| codec::write(t, &self.places)) {
            let entry = Entry {
                format: self.format,
                bytes,
                used: true,
                old: self.cache.types.get(&key).is_some_and(|e| e.old),
            };
            self.cache.types.insert(key, entry);
            self.cache.changed = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A whole cache with one entry of each kind, and its bytes.
    fn one() -> Vec<u8> {
        let mut cache = Cache::default();
        cache.judged("module m\n", true);
        let entry = Entry {
            format: true,
            bytes: vec![1, 2, 3],
            used: true,
            old: false,
        };
        cache.types.insert(7, entry);
        cache.write().expect("something to keep")
    }

    /// `bytes` with a checksum that fits them.
    fn summed(bytes: &[u8]) -> Vec<u8> {
        let held = &bytes[..bytes.len() - DIGEST];
        [held, &checksum(held).to_le_bytes()].concat()
    }

    #[test]
    fn a_cache_reads_back_what_it_wrote() {
        let mut cache = Cache::read(&one());
        assert!(cache.is_canonical("module m\n"));
        assert!(!cache.is_canonical("module n\n"));
        let entry = &cache.types[&7];
        assert!(entry.format && !entry.used);
        assert_eq!(entry.bytes, [1, 2, 3]);
    }

    #[test]
    fn another_builds_cache_is_empty() {
        let mut bytes = one();
        assert_eq!(summed(&bytes), bytes);
        let id = &mut bytes[MAGIC.len()];
        *id = if *id == b'0' { b'1' } else { b'0' };
        let cache = Cache::read(&summed(&bytes));
        assert!(cache.formats.is_empty() && cache.types.is_empty());
    }

    /// The checksum rejects damage first; the reader must not need it to.
    #[test]
    fn damage_under_a_fitting_checksum_does_not_panic() {
        let bytes = one();
        for at in 0..bytes.len() - DIGEST {
            for b in [0, 1, 0x7f, 0x80, 0xff] {
                let mut bad = bytes.clone();
                bad[at] = b;
                Cache::read(&summed(&bad));
                Cache::read(&summed(&bad[..at + DIGEST]));
            }
        }
    }

    /// An entry's bytes, any one of them changed, or cut short.
    #[test]
    fn a_damaged_entry_does_not_panic() {
        const SRC: &str = "module app\n\ntype Pct = Int in 0..=100\n\ntype Pair<A> = { a: A, n: Int }\n\nfn first<T>(x: T; y: T) -> T {\n  let _ = y\n  return x\n}\n\nfn go(xs: List<Int>) -> Result<Pct, String> {\n  let p = Pair(a: first(1, y: 2), n: xs.len() / 3)\n  let f = fn(k: Int) -> Int { k + p.a }\n  return match Pct.of(f(p.n)) {\n    Some(v) => Ok(v),\n    None => Err(f\"no {p.n}\"),\n  }\n}\n";
        let src = || crate::PackageSource {
            manifest: b"[package]\nname = \"app\"\n".to_vec(),
            files: vec![("src/main.agl".into(), SRC.into())],
        };
        let mut cache = Cache::default();
        let build = crate::build::load_build(src(), "/app", &mut |_, _| None);
        assert!(crate::build::check_build_cached(build, &mut cache).is_clean());
        let file = agl_syntax::SourceFile::new("src/main.agl", SRC);
        let units = [Unit {
            parsed: Some(agl_syntax::parse_file(file.text())),
            file,
            diagnostics: Vec::new(),
            synthetic: None,
            example_words: Vec::new(),
            package: 0,
        }];
        let places = Places::new(&units);
        let entry = cache.types.values().next().expect("the file's entry");
        assert!(codec::read(&entry.bytes, &places).is_some());
        for at in 0..entry.bytes.len() {
            assert!(codec::read(&entry.bytes[..at], &places).is_none());
            for b in 0..=u8::MAX {
                let mut bad = entry.bytes.clone();
                bad[at] = b;
                codec::read(&bad, &places);
            }
        }
    }

    #[test]
    fn an_entry_that_does_not_decode_is_dropped() {
        let mut cache = Cache::read(&one());
        let mut pass = TypePass {
            cache: &mut cache,
            places: Places::new(&[]),
            header: 0,
            format: true,
        };
        assert!(pass.kept(7).is_none());
        let kept = Cache::read(&cache.write().expect("an entry less"));
        assert!(kept.types.is_empty());
    }

    #[test]
    fn what_no_run_asked_for_is_left_out_of_the_next_write() {
        let mut cache = Cache::read(&one());
        cache.is_canonical("module m\n");
        let kept = Cache::read(&cache.write().expect("an entry less"));
        assert_eq!((kept.formats.len(), kept.types.len()), (1, 0));
        // A run that stopped early says nothing of the types it left.
        cache.cut_short();
        assert_eq!(cache.write(), None);
    }
}
