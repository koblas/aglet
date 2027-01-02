//! The real `Fs` of `agl run` (DOC-SPEC 13 `std.fs` and "Narrowing";
//! design 846, decisions AR-27 to AR-32), on the host through `rustix`.
//! Nothing here sees an AGL value: each operation takes a [`Lens`] and
//! paths and gives a [`Fault`] or an owned host value, so a helper job
//! can run it (design 844).
//!
//! The world (no [`Place`]) follows the host: the path as written, links
//! followed, `..` physical. A view is a path, never a held descriptor:
//! each call opens the world path and walks every layer's segments and
//! the operation's, one `openat` with `O_NOFOLLOW` a component, keeping a
//! floor per layer, so neither `..` nor a link leaves the view. The
//! simulated `Fs` (`natives/fs.rs`) is the behavioural model; errors match
//! its fault sites, the path as the caller wrote it.

use rustix::fd::{AsFd, BorrowedFd, OwnedFd};
use rustix::fs::{AtFlags, CWD, FileType, Mode, OFlags};
use rustix::io::Errno;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// How many links one walk follows; one more is `Failed("too many
/// links")`.
const MAX_LINKS: usize = 40;

/// A view `dir` made under the real `Io`: the world path as written
/// (`""` is `.`), then each nested `dir`'s segments, a layer each.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Place {
    world: String,
    layers: Vec<Vec<String>>,
}

impl Place {
    /// The view `io.fs.dir(path)` makes.
    pub(crate) fn of(path: &str) -> Place {
        Place {
            world: path.to_string(),
            layers: Vec::new(),
        }
    }

    /// The view `dir(path)` on this one makes: one more layer.
    pub(crate) fn under(&self, path: &str) -> Place {
        let mut p = self.clone();
        p.layers.push(segments(path));
        p
    }

    /// The name `stat` gives the view's root: its last segment as written.
    fn root_name(&self) -> String {
        let last = self
            .layers
            .iter()
            .rev()
            .flat_map(|l| l.iter().rev())
            .next()
            .cloned()
            .unwrap_or_else(|| base_name(&self.world).to_string());
        if last == ".." { String::new() } else { last }
    }
}

/// What a real `Fs` sees: the world or a view, and whether a write may
/// only add (NC-1).
#[derive(Clone, Debug)]
pub(crate) struct Lens {
    pub(crate) place: Option<Arc<Place>>,
    pub(crate) add_only: bool,
}

/// An operation's failure: an `fs.Error` variant and its field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Fault {
    pub(crate) variant: &'static str,
    pub(crate) field: String,
}

fn not_found(shown: &str) -> Fault {
    Fault {
        variant: "NotFound",
        field: shown.to_string(),
    }
}

fn denied(shown: &str) -> Fault {
    Fault {
        variant: "Denied",
        field: shown.to_string(),
    }
}

fn exists(shown: &str) -> Fault {
    Fault {
        variant: "Exists",
        field: shown.to_string(),
    }
}

fn failed(why: &str) -> Fault {
    Fault {
        variant: "Failed",
        field: why.to_string(),
    }
}

/// The `fs.Error` of host error `e` on the path written `shown` (decision
/// AR-29): fixed texts, never `strerror`, so both modes print the same.
pub(crate) fn fault(e: Errno, shown: &str) -> Fault {
    match e {
        Errno::NOENT | Errno::NOTDIR => not_found(shown),
        Errno::ACCESS | Errno::PERM | Errno::ROFS | Errno::INVAL | Errno::BUSY => denied(shown),
        Errno::EXIST => exists(shown),
        Errno::ISDIR => failed("is a directory"),
        Errno::LOOP => failed("too many links"),
        e => failed(&format!("host error {}", e.raw_os_error())),
    }
}

/// The `fs.Error` of a failed link, which publishes an add: one the file
/// system cannot make is `Failed`, where `EPERM` is `Denied` elsewhere
/// (NC-3).
fn link_fault(e: Errno, shown: &str) -> Fault {
    // `NOTSUP` is another number than `OPNOTSUPP` only on macOS.
    if [Errno::PERM, Errno::NOTSUP, Errno::OPNOTSUPP].contains(&e) {
        return failed("hard links are not supported");
    }
    fault(e, shown)
}

/// `p` as SM-9 normalises it, for the checks the simulated `Fs` makes on
/// the canonical path before any lookup: `.` and empty segments dropped,
/// `..` resolved against the segments before it, and whether it starts at
/// the host's `/` (in a view a leading `/` is the view's root). `None` when
/// a `..` climbs above where `p` starts, which only the walk can judge.
fn lexical<'p>(lens: &Lens, p: &'p str) -> Option<(bool, Vec<&'p str>)> {
    let mut segs = Vec::new();
    for s in p.split('/') {
        match s {
            "" | "." => {}
            ".." => {
                segs.pop()?;
            }
            s => segs.push(s),
        }
    }
    Some((lens.place.is_none() && p.starts_with('/'), segs))
}

/// Whether `p` names the root of what `lens` sees, `.` in the world: every
/// write's root rule (SM-17) holds there whatever is on the host.
fn at_root(lens: &Lens, p: &str) -> bool {
    matches!(lexical(lens, p), Some((false, segs)) if segs.is_empty())
}

/// Whether `to` is lexically inside `from`'s subtree, below it.
fn lexically_under(lens: &Lens, from: &str, to: &str) -> bool {
    match (lexical(lens, from), lexical(lens, to)) {
        (Some((fa, f)), Some((ta, t))) => fa == ta && t.len() > f.len() && t.starts_with(&f),
        _ => false,
    }
}

/// A path's segments: `/`, empty and `.` dropped, `..` kept.
fn segments(p: &str) -> Vec<String> {
    p.split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .map(str::to_string)
        .collect()
}

fn base_name(p: &str) -> &str {
    let p = p.trim_end_matches('/');
    p.rsplit('/').next().unwrap_or(p)
}

/// A directory an operation acts in: the current one, or one opened.
#[derive(Debug)]
enum Dir {
    Cwd,
    Fd(OwnedFd),
}

impl Dir {
    fn fd(&self) -> BorrowedFd<'_> {
        match self {
            Dir::Cwd => CWD,
            Dir::Fd(f) => f.as_fd(),
        }
    }
}

/// Where a path leads.
#[derive(Debug)]
enum Spot {
    /// The view's root, a directory.
    Root(OwnedFd),
    /// Name `name` in `dir`. `root`: it is the view's root, which is not
    /// a directory or is missing. `follows`: the host follows a final link
    /// (the world); a view's walk has already followed it.
    Leaf {
        dir: Dir,
        name: String,
        root: bool,
        follows: bool,
    },
}

fn dir_flags() -> OFlags {
    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC
}

/// Where `p` leads under `lens`, a final link followed when `follow`.
fn resolve(lens: &Lens, p: &str, follow: bool) -> Result<Spot, Fault> {
    match &lens.place {
        None => Ok(Spot::Leaf {
            dir: Dir::Cwd,
            name: if p.is_empty() { ".".into() } else { p.into() },
            root: false,
            follows: follow,
        }),
        Some(place) => walk(place, p, follow, &mut None),
    }
}

/// The walk of a view (design 846): every layer's segments, then `p`'s.
/// `named` gets the last name of `p` as walked when a final link is
/// followed, the name `stat` gives.
fn walk(place: &Place, p: &str, follow: bool, named: &mut Option<String>) -> Result<Spot, Fault> {
    let world = if place.world.is_empty() {
        "."
    } else {
        place.world.as_str()
    };
    let base = match rustix::fs::openat(
        CWD,
        world,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(Errno::NOENT | Errno::NOTDIR) if place.layers.is_empty() => {
            return not_a_dir_root(Dir::Cwd, world.to_string(), true, p);
        }
        Err(e) => return Err(fault(e, p)),
    };
    let mut stack: Vec<(OwnedFd, String)> = vec![(base, String::new())];
    let mut links = 0usize;
    let layers = place.layers.len();
    for (k, layer) in place.layers.iter().enumerate() {
        let floor = stack.len();
        let mut todo: VecDeque<String> = layer.iter().cloned().collect();
        while let Some(seg) = todo.pop_front() {
            if seg == ".." {
                pop(&mut stack, floor, p)?;
                continue;
            }
            let last = todo.is_empty() && k + 1 == layers;
            match step(&mut stack, &seg, &mut todo, &mut links, p)? {
                Stepped::Done => {}
                Stepped::Missing(e) if last && matches!(e, Errno::NOENT | Errno::NOTDIR) => {
                    let (fd, _) = stack.pop().ok_or_else(|| failed("walk"))?;
                    return not_a_dir_root(Dir::Fd(fd), seg, false, p);
                }
                Stepped::Missing(e) => return Err(fault(e, p)),
            }
        }
    }
    let floor = stack.len();
    let mut todo: VecDeque<String> = segments(p).into();
    while let Some(seg) = todo.pop_front() {
        if seg == ".." {
            pop(&mut stack, floor, p)?;
            continue;
        }
        if todo.is_empty() {
            let (top, _) = stack.last().ok_or_else(|| failed("walk"))?;
            if follow && let Some(target) = link(top, &seg)? {
                named.get_or_insert(seg);
                splice(&mut todo, &target, &mut links, p)?;
                continue;
            }
            let (fd, _) = stack.pop().ok_or_else(|| failed("walk"))?;
            return Ok(Spot::Leaf {
                dir: Dir::Fd(fd),
                name: seg,
                root: false,
                follows: false,
            });
        }
        match step(&mut stack, &seg, &mut todo, &mut links, p)? {
            Stepped::Done => {}
            Stepped::Missing(e) => return Err(fault(e, p)),
        }
    }
    if stack.len() == floor {
        let (fd, _) = stack.pop().ok_or_else(|| failed("walk"))?;
        return Ok(Spot::Root(fd));
    }
    let (_, name) = stack.pop().ok_or_else(|| failed("walk"))?;
    let (fd, _) = stack.pop().ok_or_else(|| failed("walk"))?;
    Ok(Spot::Leaf {
        dir: Dir::Fd(fd),
        name,
        root: false,
        follows: false,
    })
}

/// The spot of `p` in a view whose root, `name` in `dir`, is not a
/// directory or is missing: the root itself when `p` names it (SM-17's
/// rules), `Denied` when it climbs above it, else `NotFound`.
fn not_a_dir_root(dir: Dir, name: String, follows: bool, p: &str) -> Result<Spot, Fault> {
    let mut depth = 0usize;
    for s in segments(p) {
        if s == ".." {
            depth = depth.checked_sub(1).ok_or_else(|| denied(p))?;
        } else {
            depth += 1;
        }
    }
    if depth > 0 {
        return Err(not_found(p));
    }
    Ok(Spot::Leaf {
        dir,
        name,
        root: true,
        follows,
    })
}

/// Pops the top directory: `Denied` below `floor`.
fn pop(stack: &mut Vec<(OwnedFd, String)>, floor: usize, p: &str) -> Result<(), Fault> {
    if stack.len() <= floor {
        return Err(denied(p));
    }
    stack.pop();
    Ok(())
}

enum Stepped {
    Done,
    /// The component is not there, or not a directory.
    Missing(Errno),
}

/// Enters directory `seg` of the top one, or splices the link `seg` is
/// in front of `todo`.
fn step(
    stack: &mut Vec<(OwnedFd, String)>,
    seg: &str,
    todo: &mut VecDeque<String>,
    links: &mut usize,
    p: &str,
) -> Result<Stepped, Fault> {
    let (top, _) = stack.last().ok_or_else(|| failed("walk"))?;
    match rustix::fs::openat(top, seg, dir_flags(), Mode::empty()) {
        Ok(fd) => {
            stack.push((fd, seg.to_string()));
            Ok(Stepped::Done)
        }
        Err(e @ (Errno::LOOP | Errno::NOTDIR)) => match link(top, seg)? {
            Some(target) => {
                splice(todo, &target, links, p)?;
                Ok(Stepped::Done)
            }
            None => Ok(Stepped::Missing(e)),
        },
        Err(Errno::NOENT) => Ok(Stepped::Missing(Errno::NOENT)),
        Err(e) => Err(fault(e, p)),
    }
}

/// The target of link `name` in `dir`, `None` when it is no link.
fn link(dir: &OwnedFd, name: &str) -> Result<Option<String>, Fault> {
    match rustix::fs::readlinkat(dir, name, Vec::new()) {
        Ok(t) => match t.into_string() {
            Ok(s) => Ok(Some(s)),
            Err(_) => Err(failed("not UTF-8 text")),
        },
        Err(_) => Ok(None),
    }
}

/// Puts a relative link target's segments in front of `todo`: an absolute
/// one is `Denied`, more than [`MAX_LINKS`] is `Failed`.
fn splice(
    todo: &mut VecDeque<String>,
    target: &str,
    links: &mut usize,
    p: &str,
) -> Result<(), Fault> {
    *links += 1;
    if *links > MAX_LINKS {
        return Err(failed("too many links"));
    }
    if target.starts_with('/') {
        return Err(denied(p));
    }
    for s in segments(target).into_iter().rev() {
        todo.push_front(s);
    }
    Ok(())
}

/// A file's or directory's entry (AR-32): `modified` in nanoseconds since
/// 1970, the epoch of the real `Clock.now`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Info {
    pub(crate) name: String,
    pub(crate) size: u64,
    pub(crate) is_dir: bool,
    pub(crate) modified: i128,
}

fn info(name: String, st: &rustix::fs::Stat) -> Info {
    let is_dir = FileType::from_raw_mode(st.st_mode) == FileType::Directory;
    let secs = i128::from(st.st_mtime);
    let nanos = i128::from(st.st_mtime_nsec);
    Info {
        name,
        size: if is_dir {
            0
        } else {
            u64::try_from(st.st_size).unwrap_or(0)
        },
        is_dir,
        modified: secs.saturating_mul(1_000_000_000).saturating_add(nanos),
    }
}

fn is_dir(st: &rustix::fs::Stat) -> bool {
    FileType::from_raw_mode(st.st_mode) == FileType::Directory
}

fn at_flags(follows: bool) -> AtFlags {
    if follows {
        AtFlags::empty()
    } else {
        AtFlags::SYMLINK_NOFOLLOW
    }
}

/// Opens the file `name` in `dir` for reading: `is a directory` for a
/// directory, at the call (ST-13).
fn open_file(dir: &Dir, name: &str, follows: bool, p: &str) -> Result<OwnedFd, Fault> {
    let fd = open_any(dir, name, follows, p)?;
    let st = rustix::fs::fstat(&fd).map_err(|e| fault(e, p))?;
    if is_dir(&st) {
        return Err(failed("is a directory"));
    }
    Ok(fd)
}

fn open_any(dir: &Dir, name: &str, follows: bool, p: &str) -> Result<OwnedFd, Fault> {
    let mut flags = OFlags::RDONLY | OFlags::CLOEXEC;
    if !follows {
        flags |= OFlags::NOFOLLOW;
    }
    rustix::fs::openat(dir.fd(), name, flags, Mode::empty()).map_err(|e| fault(e, p))
}

/// `Fs.open`: a descriptor of the file `p` names.
pub(crate) fn open(lens: &Lens, p: &str) -> Result<OwnedFd, Fault> {
    match resolve(lens, p, true)? {
        Spot::Root(_) => Err(failed("is a directory")),
        Spot::Leaf {
            dir, name, follows, ..
        } => open_file(&dir, &name, follows, p),
    }
}

/// `Fs.read_string` and `Fs.read_bytes`: the file's bytes.
pub(crate) fn read(lens: &Lens, p: &str) -> Result<Vec<u8>, Fault> {
    let fd = open(lens, p)?;
    let mut out = Vec::new();
    loop {
        let got = read_some(&fd, 1 << 16).map_err(|e| fault(e, p))?;
        if got.is_empty() {
            return Ok(out);
        }
        out.extend(got);
    }
}

/// One `read` of up to `max` bytes; empty at the end.
pub(crate) fn read_some(fd: &OwnedFd, max: usize) -> Result<Vec<u8>, Errno> {
    let mut buf = vec![0u8; max.clamp(1, 1 << 20)];
    loop {
        match rustix::io::read(fd, &mut buf) {
            Ok(n) => {
                buf.truncate(n);
                return Ok(buf);
            }
            Err(Errno::INTR) => {}
            Err(e) => return Err(e),
        }
    }
}

/// `Fs.stat`: a final link followed, the entry named as `p` is, before
/// the link (`os.Root`'s naming).
pub(crate) fn stat(lens: &Lens, p: &str) -> Result<Info, Fault> {
    let mut named = None;
    let spot = match &lens.place {
        Some(place) => walk(place, p, true, &mut named)?,
        None => resolve(lens, p, true)?,
    };
    match spot {
        Spot::Root(fd) => {
            let st = rustix::fs::fstat(&fd).map_err(|e| fault(e, p))?;
            let name = named.or_else(|| lens.place.as_deref().map(Place::root_name));
            Ok(info(name.unwrap_or_default(), &st))
        }
        Spot::Leaf {
            dir,
            name,
            follows,
            root,
        } => {
            let st = rustix::fs::statat(dir.fd(), name.as_str(), at_flags(follows))
                .map_err(|e| fault(e, p))?;
            let shown = match (root, lens.place.as_deref()) {
                (true, Some(pl)) => pl.root_name(),
                _ => named.unwrap_or_else(|| base_name(&name).to_string()),
            };
            Ok(info(shown, &st))
        }
    }
}

/// The prefix of this process's temporary names, which `list` hides
/// (ST-2).
fn temp_prefix() -> String {
    format!(".agl-{}-", std::process::id())
}

/// `Fs.list`: the entries in name order, each a link's own (AR-32).
pub(crate) fn list(lens: &Lens, p: &str) -> Result<Vec<Info>, Fault> {
    let fd = match resolve(lens, p, true)? {
        Spot::Root(fd) => fd,
        Spot::Leaf {
            dir, name, follows, ..
        } => {
            let fd = open_any(&dir, &name, follows, p)?;
            let st = rustix::fs::fstat(&fd).map_err(|e| fault(e, p))?;
            if !is_dir(&st) {
                return Err(failed("not a directory"));
            }
            fd
        }
    };
    let hidden = temp_prefix();
    let mut out = Vec::new();
    let entries = rustix::fs::Dir::read_from(&fd).map_err(|e| fault(e, p))?;
    for e in entries {
        let e = e.map_err(|e| fault(e, p))?;
        let Ok(name) = e.file_name().to_str() else {
            return Err(failed("not UTF-8 text"));
        };
        if name == "." || name == ".." || name.starts_with(&hidden) {
            continue;
        }
        let st = match rustix::fs::statat(&fd, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(st) => st,
            // Gone since it was listed.
            Err(Errno::NOENT) => continue,
            Err(e) => return Err(fault(e, p)),
        };
        out.push(info(name.to_string(), &st));
    }
    out.sort_by(|a, b| a.name.as_bytes().cmp(b.name.as_bytes()));
    Ok(out)
}

/// A file written to a temporary name beside where it goes (AR-30):
/// [`Staged::publish`] puts it in place; dropped first, it is unlinked.
#[derive(Debug)]
pub(crate) struct Staged {
    dir: OwnedFd,
    /// Empty once it is gone.
    tmp: String,
    leaf: String,
    file: Option<OwnedFd>,
    /// Whether it may only be added, never replace what is there.
    add_only: bool,
}

impl Staged {
    /// Appends `data` to the staged file.
    pub(crate) fn write(&mut self, data: &[u8]) -> Result<(), Errno> {
        let Some(f) = &self.file else {
            return Err(Errno::BADF);
        };
        let mut rest = data;
        while !rest.is_empty() {
            match rustix::io::write(f, rest) {
                Ok(0) => return Err(Errno::IO),
                Ok(n) => rest = rest.get(n..).unwrap_or_default(),
                Err(Errno::INTR) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    /// Puts the file in place, written `shown`: the publishing step, which
    /// the worker runs. A rename replaces what is there. An add links the
    /// file to its name, which fails with `Exists` when the name is taken,
    /// and the drop then removes the temporary name; an add whose
    /// temporary name stays has still succeeded (NC-3).
    pub(crate) fn publish(mut self, shown: &str) -> Result<(), Fault> {
        self.file = None;
        let (dir, tmp, leaf) = (&self.dir, self.tmp.as_str(), self.leaf.as_str());
        if self.add_only {
            return rustix::fs::linkat(dir, tmp, dir, leaf, AtFlags::empty())
                .map_err(|e| link_fault(e, shown));
        }
        rustix::fs::renameat(dir, tmp, dir, leaf).map_err(|e| fault(e, shown))?;
        self.tmp.clear();
        Ok(())
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        self.file = None;
        if !self.tmp.is_empty() {
            let _ = rustix::fs::unlinkat(&self.dir, self.tmp.as_str(), AtFlags::empty());
        }
    }
}

static TEMPS: AtomicU64 = AtomicU64::new(0);

/// The directory and name a world write to `p` goes to, a final link
/// followed as the host would when `follow`.
fn world_target(p: &str, follow: bool) -> Result<(OwnedFd, String), Fault> {
    let mut path = if p.is_empty() {
        ".".to_string()
    } else {
        p.to_string()
    };
    for _ in 0..=MAX_LINKS {
        let trimmed = match path.trim_end_matches('/') {
            "" => "/",
            t => t,
        };
        let (parent, leaf) = match trimmed.rsplit_once('/') {
            Some(("", leaf)) => ("/", leaf),
            Some((parent, leaf)) => (parent, leaf),
            None => (".", trimmed),
        };
        let dir = rustix::fs::openat(
            CWD,
            parent,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|e| fault(e, p))?;
        let leaf = if leaf.is_empty() { "." } else { leaf };
        if !follow {
            return Ok((dir, leaf.to_string()));
        }
        match link(&dir, leaf)? {
            Some(t) if t.starts_with('/') => path = t,
            Some(t) => path = format!("{parent}/{t}"),
            None => return Ok((dir, leaf.to_string())),
        }
    }
    Err(failed("too many links"))
}

/// Whether world path `p` names a directory by ending in `/`.
fn names_dir(lens: &Lens, p: &str) -> bool {
    lens.place.is_none() && p.ends_with('/')
}

/// The directory and name a write to `p` goes to, a link there followed,
/// checked as the simulated `creatable` does.
fn write_target(lens: &Lens, p: &str) -> Result<(OwnedFd, String), Fault> {
    if at_root(lens, p) || names_dir(lens, p) {
        return Err(failed("is a directory"));
    }
    let (dir, leaf) = match resolve(lens, p, true)? {
        Spot::Root(_) | Spot::Leaf { root: true, .. } => return Err(failed("is a directory")),
        Spot::Leaf {
            dir: Dir::Cwd,
            name,
            ..
        } => world_target(&name, true)?,
        Spot::Leaf {
            dir: Dir::Fd(fd),
            name,
            ..
        } => (fd, name),
    };
    match rustix::fs::statat(&dir, leaf.as_str(), AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) if is_dir(&st) => Err(failed("is a directory")),
        Ok(_) | Err(Errno::NOENT) => Ok((dir, leaf)),
        Err(e) => Err(fault(e, p)),
    }
}

/// The directory and name an add of `p` goes to, in NC-1's order: above
/// the view's root is `Denied`; the root, and a path where anything is, a
/// link whatever it points at included, is `Exists`; then the checks of a
/// write.
fn add_target(lens: &Lens, p: &str) -> Result<(OwnedFd, String), Fault> {
    let spot = resolve(lens, p, false);
    let above = matches!(&spot, Err(f) if f.variant == "Denied");
    if at_root(lens, p) && !above {
        return Err(exists(p));
    }
    let (dir, leaf) = match spot? {
        Spot::Root(_) | Spot::Leaf { root: true, .. } => return Err(exists(p)),
        Spot::Leaf {
            dir: Dir::Cwd,
            name,
            ..
        } => world_target(&name, false)?,
        Spot::Leaf {
            dir: Dir::Fd(fd),
            name,
            ..
        } => (fd, name),
    };
    match rustix::fs::statat(&dir, leaf.as_str(), AtFlags::SYMLINK_NOFOLLOW) {
        Ok(_) => Err(exists(p)),
        Err(Errno::NOENT) if names_dir(lens, p) => Err(failed("is a directory")),
        Err(Errno::NOENT) => Ok((dir, leaf)),
        Err(e) => Err(fault(e, p)),
    }
}

/// The first half of a whole-file write or of `create` (AR-30): the
/// checks, then `data` written to a temporary file beside the target,
/// which nothing sees until it is published.
pub(crate) fn stage(lens: &Lens, p: &str, data: &[u8]) -> Result<Staged, Fault> {
    let (dir, leaf) = if lens.add_only {
        add_target(lens, p)?
    } else {
        write_target(lens, p)?
    };
    let n = TEMPS.fetch_add(1, Ordering::Relaxed);
    let tmp = format!("{}{n}", temp_prefix());
    let file = rustix::fs::openat(
        &dir,
        tmp.as_str(),
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o666),
    )
    .map_err(|e| fault(e, p))?;
    let mut s = Staged {
        dir,
        tmp,
        leaf,
        file: Some(file),
        add_only: lens.add_only,
    };
    s.write(data).map_err(|e| fault(e, p))?;
    Ok(s)
}

/// `Fs.make_dir`: one level.
pub(crate) fn make_dir(lens: &Lens, p: &str) -> Result<(), Fault> {
    if at_root(lens, p) {
        return Err(exists(p));
    }
    match resolve(lens, p, false)? {
        Spot::Root(_) | Spot::Leaf { root: true, .. } => Err(exists(p)),
        Spot::Leaf { dir, name, .. } => {
            rustix::fs::mkdirat(dir.fd(), name.as_str(), Mode::from_raw_mode(0o777))
                .map_err(|e| fault(e, p))
        }
    }
}

/// `Fs.remove`: a file, a link or an empty directory.
pub(crate) fn remove(lens: &Lens, p: &str) -> Result<(), Fault> {
    if at_root(lens, p) {
        return Err(denied(p));
    }
    match resolve(lens, p, false)? {
        Spot::Root(_) | Spot::Leaf { root: true, .. } => Err(denied(p)),
        Spot::Leaf { dir, name, .. } => {
            let st = rustix::fs::statat(dir.fd(), name.as_str(), AtFlags::SYMLINK_NOFOLLOW)
                .map_err(|e| fault(e, p))?;
            if is_dir(&st) {
                rustix::fs::unlinkat(dir.fd(), name.as_str(), AtFlags::REMOVEDIR).map_err(|e| {
                    match e {
                        Errno::NOTEMPTY | Errno::EXIST => failed("directory not empty"),
                        e => fault(e, p),
                    }
                })
            } else {
                rustix::fs::unlinkat(dir.fd(), name.as_str(), AtFlags::empty())
                    .map_err(|e| fault(e, p))
            }
        }
    }
}

/// `Fs.rename`, checked in the simulated `Fs`'s order (design 846): the
/// root and own-subtree rules on the paths as written, before `from` is
/// looked up.
pub(crate) fn rename(lens: &Lens, from: &str, to: &str) -> Result<(), Fault> {
    if at_root(lens, from) || at_root(lens, to) || lexically_under(lens, from, to) {
        return Err(denied(to));
    }
    let src = resolve(lens, from, false)?;
    let dst = match resolve(lens, to, false) {
        Ok(s) => Ok(s),
        Err(f) if f.variant == "NotFound" => Err(f),
        Err(f) => return Err(f),
    };
    let is_root = |s: &Spot| matches!(s, Spot::Root(_) | Spot::Leaf { root: true, .. });
    if is_root(&src) || dst.as_ref().is_ok_and(is_root) {
        return Err(denied(to));
    }
    let Spot::Leaf {
        dir: sdir,
        name: sname,
        ..
    } = src
    else {
        return Err(denied(to));
    };
    let from_st = rustix::fs::statat(sdir.fd(), sname.as_str(), AtFlags::SYMLINK_NOFOLLOW)
        .map_err(|e| fault(e, from))?;
    let Spot::Leaf {
        dir: ddir,
        name: dname,
        ..
    } = dst?
    else {
        return Err(denied(to));
    };
    match rustix::fs::statat(ddir.fd(), dname.as_str(), AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) if is_dir(&st) || is_dir(&from_st) => return Err(exists(to)),
        Ok(_) | Err(Errno::NOENT) => {}
        Err(e) => return Err(fault(e, to)),
    }
    rustix::fs::renameat(sdir.fd(), sname.as_str(), ddir.fd(), dname.as_str())
        .map_err(|e| fault(e, to))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    /// A fresh directory under the system's temporary one, removed at drop.
    struct Tree(PathBuf);

    impl Tree {
        fn new(tag: &str) -> Tree {
            let n = TEMPS.fetch_add(1, Ordering::Relaxed);
            let d = std::env::temp_dir().join(format!("agl-fs-{tag}-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Tree(d)
        }

        fn file(&self, p: &str, s: &str) {
            let at = self.0.join(p);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, s).unwrap();
        }

        fn link(&self, p: &str, target: &str) {
            std::os::unix::fs::symlink(target, self.0.join(p)).unwrap();
        }

        fn path(&self, p: &str) -> String {
            self.0.join(p).to_string_lossy().into_owned()
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn view(t: &Tree, root: &str, layers: &[&str]) -> Lens {
        let mut p = Place::of(&t.path(root));
        for l in layers {
            p = p.under(l);
        }
        Lens {
            place: Some(Arc::new(p)),
            add_only: false,
        }
    }

    fn text(l: &Lens, p: &str) -> Result<String, Fault> {
        read(l, p).map(|b| String::from_utf8(b).unwrap())
    }

    fn sample() -> Tree {
        let t = Tree::new("walk");
        t.file("v/x", "vx");
        t.file("v/a/y", "ay");
        t.file("v/b/z", "bz");
        t.file("out", "out");
        t.link("v/in", "a/y");
        t.link("v/up", "../b/z");
        t.link("v/a/up", "../b/z");
        t.link("v/esc", "../out");
        t.link("v/abs", "/etc/hosts");
        t.link("v/l", "b");
        for k in 0..41 {
            t.link(&format!("v/c{k}"), &format!("c{}", k + 1));
        }
        t
    }

    #[test]
    fn the_walk_keeps_every_path_inside_its_view() {
        let t = sample();
        let v = view(&t, "v", &[]);
        let a = view(&t, "v", &["a"]);
        let table: [(&Lens, &str, Result<&str, Fault>); 12] = [
            (&v, "x", Ok("vx")),
            (&v, "./a/../x", Ok("vx")),
            (&v, "/x", Ok("vx")),
            (&v, "../out", Err(denied("../out"))),
            (&v, "in", Ok("ay")),
            (&v, "a/up", Ok("bz")),
            (&v, "esc", Err(denied("esc"))),
            (&v, "abs", Err(denied("abs"))),
            (&v, "c0", Err(failed("too many links"))),
            (&v, "l/../x", Ok("vx")),
            (&a, "up", Err(denied("up"))),
            (&a, "y", Ok("ay")),
        ];
        for (l, p, want) in table {
            assert_eq!(text(l, p), want.map(str::to_string), "{p}");
        }
        let above = view(&t, "v", &[".."]);
        assert_eq!(text(&above, "out"), Err(denied("out")));
        let across = view(&t, "v", &["l"]);
        assert_eq!(text(&across, "z"), Ok("bz".into()));
    }

    #[test]
    fn a_root_that_is_no_directory_follows_the_simulated_rules() {
        let t = sample();
        let f = view(&t, "out", &[]);
        assert_eq!(text(&f, "."), Ok("out".into()));
        assert_eq!(stage(&f, ".", b"no").err(), Some(failed("is a directory")));
        let gone = view(&t, "gone", &[]);
        assert_eq!(make_dir(&gone, "."), Err(exists(".")));
        assert_eq!(stat(&gone, ".").err(), Some(not_found(".")));
        assert_eq!(stat(&gone, "x").err(), Some(not_found("x")));
        let v = view(&t, "v", &[]);
        assert_eq!(remove(&v, "."), Err(denied(".")));
        assert_eq!(rename(&v, "x", "."), Err(denied(".")));
    }

    fn world() -> Lens {
        Lens {
            place: None,
            add_only: false,
        }
    }

    #[test]
    fn the_root_rules_hold_on_the_path_as_written_before_any_lookup() {
        let t = sample();
        let gone = view(&t, "gone", &[]);
        assert_eq!(rename(&gone, "x", "."), Err(denied(".")));
        assert_eq!(rename(&view(&t, "out", &[]), "x", "."), Err(denied(".")));
        let v = view(&t, "v", &[]);
        assert_eq!(rename(&v, "gone/x", "."), Err(denied(".")));
        assert_eq!(rename(&v, "gone/x", "gone/x/y"), Err(denied("gone/x/y")));
        let nested = view(&t, "gone", &["x"]);
        assert_eq!(make_dir(&nested, "."), Err(exists(".")));
        assert_eq!(
            stage(&nested, ".", b"").err(),
            Some(failed("is a directory"))
        );
        assert_eq!(remove(&nested, "a/.."), Err(denied("a/..")));
        let deep = view(&t, "v", &["gone", "y"]);
        assert_eq!(make_dir(&deep, "."), Err(exists(".")));
        let w = world();
        assert_eq!(rename(&w, &t.path("nope"), "."), Err(denied(".")));
        assert_eq!(rename(&w, &t.path("v/x"), "a/.."), Err(denied("a/..")));
        assert_eq!(text(&v, "x"), Ok("vx".into()));
    }

    #[test]
    fn the_subtree_rule_resolves_dot_dot_first() {
        let t = sample();
        let v = view(&t, "v", &[]);
        assert_eq!(rename(&v, "a", "a/../a2"), Ok(()));
        assert_eq!(text(&v, "a2/y"), Ok("ay".into()));
        let w = world();
        let (from, to) = (t.path("v/a2"), t.path("v/a2/../a3"));
        assert_eq!(rename(&w, &from, &to), Ok(()));
        assert_eq!(text(&v, "a3/y"), Ok("ay".into()));
        assert_eq!(rename(&v, "a", "./a/b"), Err(denied("./a/b")));
    }

    #[test]
    fn stat_through_a_final_link_names_the_link() {
        let t = sample();
        t.link("v/ldin", "a");
        t.link("v/self", ".");
        let v = view(&t, "v", &[]);
        assert_eq!(
            stat(&v, "ldin").map(|i| (i.name, i.is_dir)),
            Ok(("ldin".into(), true))
        );
        assert_eq!(stat(&v, "in").map(|i| i.name), Ok("in".into()));
        assert_eq!(stat(&v, "self").map(|i| i.name), Ok("self".into()));
        assert_eq!(
            stat(&world(), &t.path("v/ldin")).map(|i| i.name),
            Ok("ldin".into())
        );
    }

    #[test]
    fn a_world_write_to_a_path_ending_in_a_slash_names_a_directory() {
        let t = sample();
        let w = world();
        let is_dir = Some(failed("is a directory"));
        assert_eq!(stage(&w, &t.path("v/x/"), b"X").err(), is_dir);
        assert_eq!(stage(&w, &t.path("v/new/"), b"X").err(), is_dir);
        assert_eq!(text(&w, &t.path("v/x")), Ok("vx".into()));
        assert_eq!(
            text(&w, &t.path("v/new")).err(),
            Some(not_found(&t.path("v/new")))
        );
    }

    #[test]
    fn errnos_map_to_fixed_errors() {
        assert_eq!(fault(Errno::NOENT, "p"), not_found("p"));
        assert_eq!(fault(Errno::NOTDIR, "p"), not_found("p"));
        for e in [
            Errno::ACCESS,
            Errno::PERM,
            Errno::ROFS,
            Errno::INVAL,
            Errno::BUSY,
        ] {
            assert_eq!(fault(e, "p"), denied("p"));
        }
        assert_eq!(fault(Errno::EXIST, "p"), exists("p"));
        assert_eq!(fault(Errno::ISDIR, "p"), failed("is a directory"));
        assert_eq!(fault(Errno::LOOP, "p"), failed("too many links"));
        let io = Errno::IO.raw_os_error();
        assert_eq!(fault(Errno::IO, "p"), failed(&format!("host error {io}")));
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn a_staged_file_is_seen_only_once_published_and_unlinked_when_dropped() {
        let t = Tree::new("stage");
        let v = view(&t, "", &[]);
        let s = stage(&v, "a", b"one").unwrap();
        assert_eq!(list(&v, ".").unwrap(), Vec::new());
        assert_eq!(names(&t.0).len(), 1);
        drop(s);
        assert!(names(&t.0).is_empty());
        stage(&v, "a", b"two").unwrap().publish("a").unwrap();
        assert_eq!(names(&t.0), vec!["a".to_string()]);
        assert_eq!(text(&v, "a"), Ok("two".into()));
    }

    fn adding(l: Lens) -> Lens {
        Lens {
            add_only: true,
            ..l
        }
    }

    #[test]
    fn an_add_refuses_every_path_where_something_is() {
        let t = sample();
        t.link("v/dangling", "nowhere");
        let add = |l: &Lens, p: &str| stage(l, p, b"no").err();
        let v = adding(view(&t, "v", &[]));
        for p in ["x", "a", "in", "l", "esc", "abs", "dangling", ".", "a/.."] {
            assert_eq!(add(&v, p), Some(exists(p)), "{p}");
        }
        for p in ["../out", "../new"] {
            assert_eq!(add(&v, p), Some(denied(p)), "{p}");
        }
        assert_eq!(add(&v, "no/x"), Some(not_found("no/x")));
        let above = adding(view(&t, "v", &[".."]));
        assert_eq!(add(&above, "."), Some(denied(".")));
        // A view whose root is missing still has one.
        let gone = adding(view(&t, "gone", &["x"]));
        assert_eq!(add(&gone, "."), Some(exists(".")));
        let w = adding(world());
        for p in ["v/x", "v/dangling", "v/dangling/", "v/esc", "v/a/"] {
            let p = t.path(p);
            assert_eq!(add(&w, &p), Some(exists(&p)), "{p}");
        }
        assert_eq!(add(&w, &t.path("v/new/")), Some(failed("is a directory")));
        assert!(!names(&t.0).iter().any(|n| n == "nowhere"));
        assert!(!names(&t.0.join("v")).iter().any(|n| n.starts_with(".agl")));
    }

    #[test]
    fn an_add_is_published_only_where_nothing_is() {
        let t = Tree::new("add");
        let v = adding(view(&t, "", &[]));
        stage(&v, "a", b"one").unwrap().publish("a").unwrap();
        assert_eq!(text(&v, "a"), Ok("one".into()));
        let late = stage(&v, "b", b"late").unwrap();
        t.link("b", "nowhere");
        assert_eq!(late.publish("b"), Err(exists("b")));
        assert_eq!(names(&t.0), vec!["a".to_string(), "b".to_string()]);
    }

    #[test]
    fn a_file_system_with_no_links_fails_an_add() {
        let unsupported = failed("hard links are not supported");
        assert_eq!(link_fault(Errno::PERM, "a"), unsupported);
        assert_eq!(link_fault(Errno::OPNOTSUPP, "a"), unsupported);
        assert_eq!(link_fault(Errno::MLINK, "a").variant, "Failed");
        assert_eq!(link_fault(Errno::EXIST, "a"), exists("a"));
        assert_eq!(link_fault(Errno::ACCESS, "a"), denied("a"));
    }

    #[test]
    fn an_abandoned_job_drops_its_result_unlinking_the_temporary_file() {
        let t = Tree::new("abandon");
        let v = view(&t, "", &[]);
        let mut p = crate::host::poll::Poller::new().unwrap();
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let (staged, seen) = std::sync::mpsc::channel::<()>();
        let job = p
            .submit(move || {
                let s = stage(&v, "a", b"x");
                staged.send(()).unwrap();
                wait.recv().unwrap();
                Box::new(s)
            })
            .unwrap();
        seen.recv().unwrap();
        assert_eq!(names(&t.0).len(), 1);
        p.abandon(job);
        go.send(()).unwrap();
        let start = std::time::Instant::now();
        while start.elapsed() < std::time::Duration::from_secs(10) && !names(&t.0).is_empty() {
            p.wait(Some(std::time::Duration::from_millis(20))).unwrap();
        }
        assert!(names(&t.0).is_empty());
        assert!(p.take(job).is_none());
    }

    /// How many of this process's descriptors refer to a file or directory
    /// of `t`, the tree included: by inode, so descriptors other test
    /// threads open meanwhile do not count.
    fn open_fds(t: &Tree) -> usize {
        use std::os::unix::fs::MetadataExt;
        let key = |m: &std::fs::Metadata| (m.dev(), m.ino());
        let mut inodes = Vec::new();
        let mut todo = vec![t.0.clone()];
        while let Some(d) = todo.pop() {
            inodes.push(key(&std::fs::metadata(&d).unwrap()));
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let m = std::fs::symlink_metadata(e.path()).unwrap();
                if m.is_dir() {
                    todo.push(e.path());
                } else {
                    inodes.push(key(&m));
                }
            }
        }
        std::fs::read_dir("/dev/fd")
            .unwrap()
            .flatten()
            // Opening `/dev/fd/N` duplicates descriptor N, whose `fstat`
            // gives the file it refers to.
            .filter_map(|e| std::fs::File::open(e.path()).ok()?.metadata().ok())
            .filter(|m| inodes.contains(&key(m)))
            .count()
    }

    #[test]
    fn no_operation_keeps_a_descriptor() {
        let t = sample();
        let v = view(&t, "v", &["a/.."]);
        assert_eq!(open_fds(&t), 0);
        let held = open(&v, "x").unwrap();
        assert_eq!(open_fds(&t), 1, "a held descriptor is counted");
        drop(held);
        let _ = text(&v, "in");
        let _ = text(&v, "c0");
        let _ = text(&v, "esc");
        let _ = list(&v, ".");
        let _ = stat(&v, "a/up");
        stage(&v, "n", b"n").unwrap().publish("n").unwrap();
        drop(stage(&v, "m", b"m"));
        let _ = make_dir(&v, "d");
        let _ = rename(&v, "n", "d/n");
        let _ = remove(&v, "d/n");
        let _ = remove(&v, "d");
        drop(open(&v, "x"));
        assert_eq!(open_fds(&t), 0);
    }
}
