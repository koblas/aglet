//! Where `agl check`, `agl test`, `agl run` and `agl build` keep what the
//! next run of the same package can reuse (design 927): one file a package
//! in the user's cache directory. What it holds is
//! [`agl_check::cache::Cache`]'s. The answer is right without it, so a
//! file that cannot be read or written is passed over in silence.

use agl_check::build::{self, Build};
use agl_check::cache::Cache;
use agl_check::{Checks, Report};
use std::ffi::OsString;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// The least source, dependencies included, worth a cache: less than this
/// is checked whole in about 25 ms.
const LEAST_SOURCE: usize = 64 * 1024;

/// How long a package's file stays when nothing writes it.
const LIFE: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// What each file's name starts with, whole or still being written.
const PREFIX: &str = "check-";

/// [`build::check_build`] of the package at `root`.
pub fn check(root: &Path, b: Build) -> Report {
    with(root, b, build::check_build, build::check_build_cached)
}

/// [`build::lower_build`] of the package at `root`, with `checks`.
pub fn lower(root: &Path, b: Build, checks: Checks) -> (Report, Option<agl_ir::Program>) {
    with(
        root,
        b,
        |b| build::lower_build(b, checks),
        |b, cache| build::lower_build_cached(b, checks, cache),
    )
}

/// The most the objects kept may take, in bytes: past it the ones used
/// longest ago go, down to half.
const OBJECTS_ROOM: u64 = 512 * 1024 * 1024;

/// How long an object stays that no build uses.
const OBJECT_LIFE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// The objects that `agl build` keeps (design 1074), each a file `<digest>.o`
/// in a directory of their own. As with a check's results, the build is right
/// without them, so what cannot be read or written is passed over.
pub struct Objects(PathBuf);

impl Objects {
    pub fn open() -> Option<Objects> {
        dir(&|name| std::env::var_os(name)).map(|d| Objects(d.join("objects")))
    }

    /// Where the object with digest `of` is, or would be.
    pub fn place(&self, of: u128) -> PathBuf {
        self.0.join(format!("{of:032x}.o"))
    }

    /// Whether an object is at `at`. Notes that it was used.
    pub fn has(&self, at: &Path) -> bool {
        let there = std::fs::symlink_metadata(at).is_ok_and(|m| m.is_file() && m.len() > 0);
        if there {
            let _ = std::fs::File::options()
                .append(true)
                .open(at)
                .and_then(|f| f.set_modified(SystemTime::now()));
        }
        there
    }

    /// Keeps the object `made` at `at`.
    pub fn keep(&self, made: &Path, at: &Path) {
        if let Ok(bytes) = std::fs::read(made) {
            let _ = put(at, &bytes);
        }
    }

    /// Removes the objects no build used for [`OBJECT_LIFE`], and more when
    /// they take over [`OBJECTS_ROOM`].
    pub fn prune(&self) {
        self.prune_to(OBJECTS_ROOM);
    }

    fn prune_to(&self, room: u64) {
        let now = SystemTime::now();
        let Ok(entries) = std::fs::read_dir(&self.0) else {
            return;
        };
        let mut kept: Vec<(Duration, u64, PathBuf)> = entries
            .flatten()
            .filter(|e| e.file_name().to_str().is_some_and(is_object))
            .filter_map(|e| {
                let m = e.metadata().ok().filter(std::fs::Metadata::is_file)?;
                let age = now.duration_since(m.modified().ok()?).unwrap_or_default();
                Some((age, m.len(), e.path()))
            })
            .collect();
        kept.sort();
        let full = kept.iter().map(|(_, len, _)| len).sum::<u64>() > room;
        let mut sum = 0;
        for (age, len, path) in kept {
            sum += len;
            if age > OBJECT_LIFE || (full && sum > room / 2) {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

/// Whether `name` is an object's, or that of the temporary file [`put`]
/// writes for one.
fn is_object(name: &str) -> bool {
    name.split_at_checked(32).is_some_and(|(hash, rest)| {
        hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            && (rest == ".o" || (rest.starts_with('.') && rest.ends_with(".tmp")))
    })
}

/// A 128-bit digest of `parts`, of two hashes that each start from their own
/// prefix. Like `check`'s it is that of one build of `agl`, which may change
/// with another.
pub fn digest(parts: &[&[u8]]) -> u128 {
    let [a, b] = [0x5au8, 0xc3].map(|prefix| {
        let mut h = DefaultHasher::new();
        (prefix, parts).hash(&mut h);
        u128::from(h.finish())
    });
    (a << 64) | b
}

fn with<T>(
    root: &Path,
    b: Build,
    alone: impl FnOnce(Build) -> T,
    cached: impl FnOnce(Build, &mut Cache) -> T,
) -> T {
    let at = (b.source_len() >= LEAST_SOURCE)
        .then(|| dir(&|name| std::env::var_os(name)))
        .flatten()
        .map(|dir| dir.join(file_name(root)));
    let Some(at) = at else {
        return alone(b);
    };
    // Opening a pipe would wait for its writer.
    let kept = std::fs::metadata(&at)
        .is_ok_and(|m| m.is_file())
        .then(|| std::fs::read(&at).unwrap_or_default());
    let mut cache = Cache::read(&kept.unwrap_or_default());
    let result = cached(b, &mut cache);
    if let Some(bytes) = cache.write() {
        // The next run does the work again.
        let _ = save(&at, &bytes);
    }
    result
}

/// The cache directory, given the environment: `$AGL_CACHE_DIR`, where the
/// empty string means none; else `agl` in `$XDG_CACHE_HOME` or in the
/// platform's own place under `$HOME`.
fn dir(var: &dyn Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    if let Some(dir) = var("AGL_CACHE_DIR") {
        return (!dir.is_empty()).then(|| dir.into());
    }
    let set = |name| var(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let caches = set("XDG_CACHE_HOME").or_else(|| {
        let own = if cfg!(target_os = "macos") {
            "Library/Caches"
        } else {
            ".cache"
        };
        set("HOME").map(|home| home.join(own))
    })?;
    Some(caches.join("agl"))
}

/// The name of the file for the package at `root`, by its absolute path.
fn file_name(root: &Path) -> String {
    let mut h = DefaultHasher::new();
    crate::driver::absolute(root).hash(&mut h);
    format!("{PREFIX}{:016x}", h.finish())
}

/// Puts `bytes` at `at` as [`put`] does, then removes the
/// files of packages not checked lately.
fn save(at: &Path, bytes: &[u8]) -> std::io::Result<()> {
    put(at, bytes)?;
    at.parent().map_or(Ok(()), prune)
}

/// Puts `bytes` at `at` whole, through a file beside it.
fn put(at: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let Some(dir) = at.parent() else {
        return Ok(());
    };
    std::fs::create_dir_all(dir)?;
    let tmp = at.with_extension(format!("{}.tmp", std::process::id()));
    // What has the name already is a dead process's, or a link, which a
    // plain write would follow.
    let _ = std::fs::remove_file(&tmp);
    let done = create(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, at));
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

/// Writes `bytes` to a new file at `at`, where nothing may be.
fn create(at: &Path, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(at)?
        .write_all(bytes)
}

/// Removes each file of `dir` that [`save`] made and no run wrote for
/// [`LIFE`]. The directory may hold a user's own files.
fn prune(dir: &Path) -> std::io::Result<()> {
    let now = SystemTime::now();
    for entry in std::fs::read_dir(dir)?.flatten() {
        if !entry.file_name().to_str().is_some_and(is_ours) {
            continue;
        }
        let old = (entry.metadata().ok())
            .filter(std::fs::Metadata::is_file)
            .and_then(|m| now.duration_since(m.modified().ok()?).ok())
            .is_some_and(|age| age > LIFE);
        if old {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    Ok(())
}

/// Whether `name` is one of [`file_name`]'s, or of the temporary file
/// [`save`] writes for one.
fn is_ours(name: &str) -> bool {
    let Some((hash, rest)) = (name.strip_prefix(PREFIX)).and_then(|n| n.split_at_checked(16))
    else {
        return false;
    };
    let pid = rest
        .strip_prefix('.')
        .and_then(|r| r.strip_suffix(".tmp"))
        .is_some_and(|pid| !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()));
    let digit = |b| matches!(b, b'0'..=b'9' | b'a'..=b'f');
    hash.bytes().all(digit) && (rest.is_empty() || pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_variable_set_names_the_directory() {
        let at = |vars: &[(&str, &str)]| {
            dir(&|name| {
                let (_, v) = vars.iter().find(|(n, _)| *n == name)?;
                Some(OsString::from(v))
            })
        };
        let home = ("HOME", "/home/a");
        let xdg = ("XDG_CACHE_HOME", "/xdg");
        assert_eq!(
            at(&[("AGL_CACHE_DIR", "/own"), xdg, home]),
            Some("/own".into())
        );
        assert_eq!(at(&[("AGL_CACHE_DIR", ""), xdg, home]), None);
        assert_eq!(at(&[xdg, home]), Some("/xdg/agl".into()));
        let own = if cfg!(target_os = "macos") {
            "/home/a/Library/Caches/agl"
        } else {
            "/home/a/.cache/agl"
        };
        assert_eq!(at(&[("XDG_CACHE_HOME", ""), home]), Some(own.into()));
        assert_eq!(at(&[]), None);
    }

    /// Another process's leftover, or a link put there to be written
    /// through.
    #[cfg(unix)]
    #[test]
    fn a_link_at_the_temporary_name_is_not_written_through() {
        let dir = std::env::temp_dir().join(format!("agl-927-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create");
        let theirs = dir.join("theirs");
        std::fs::write(&theirs, "theirs").expect("write");
        let at = dir.join("check-0123456789abcdef");
        let tmp = dir.join(format!("check-0123456789abcdef.{}.tmp", std::process::id()));
        std::os::unix::fs::symlink(&theirs, &tmp).expect("link");
        save(&at, b"ours").expect("saved");
        assert_eq!(std::fs::read(&theirs).expect("read"), b"theirs");
        assert_eq!(std::fs::read(&at).expect("read"), b"ours");
        assert!(at.symlink_metadata().expect("there").is_file());
        std::fs::remove_dir_all(&dir).expect("remove");
    }

    #[test]
    fn only_objects_unused_for_a_week_or_past_the_room_go() {
        let dir = std::env::temp_dir().join(format!("agl-1074-prune-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let objects = Objects(dir.clone());
        let day = Duration::from_secs(24 * 60 * 60);
        let put_aged = |at: &Path, days: u32| {
            put(at, &[0; 100]).expect("put");
            let file = std::fs::File::options()
                .append(true)
                .open(at)
                .expect("open");
            file.set_modified(SystemTime::now() - day * days)
                .expect("age");
        };
        let at = |n: u128| objects.place(n);
        for (n, days) in [(1, 1), (2, 2), (3, 3), (4, 8)] {
            put_aged(&at(n), days);
        }
        let theirs = dir.join("notes.o");
        put_aged(&theirs, 90);
        let there = || [1, 2, 3, 4].map(|n| at(n).exists());

        objects.prune_to(1000);
        assert_eq!(there(), [true, true, true, false]);
        // A use makes the oldest the newest.
        assert!(objects.has(&at(3)));
        objects.prune_to(250);
        assert_eq!(there(), [false, false, true, false]);
        assert!(theirs.exists());
        assert!(!objects.has(&at(4)));
        std::fs::remove_dir_all(&dir).expect("remove");
    }
}
