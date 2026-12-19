//! The real halves of the `agl_rt_fs_*` entry points (`sim/fs.rs`
//! `entry`), on the worker: each call's io point is already past (the
//! emitted code's). Work that reads or writes data runs as one helper job
//! the task parks on; the publishing steps (`renameat` of a whole-file
//! write and of `finish`, `make_dir`, `remove`, `rename`) run here, after
//! it. A call cut short while parked gives [`CUT`] and has published
//! nothing: its job is abandoned and its record dropped when it arrives
//! (AR-31). Outcomes are `sim/fs.rs`'s, the field of an error written to
//! `out` as a new string.

pub(crate) use super::Lens;
use super::{Bytes, Listing};
use super::{
    CUT, Done, Fault, Fd, Staged, Work, drop_job, failed, fault, finish_job, job, run_job,
};
use crate::Str;
use crate::chan::Wait;
use crate::count::Drop;
use crate::list;
use crate::poll::{self, HostWait, Poller};
use crate::sched::run::{Scope, agl_rt_io_point, block, blocked, internal, running_scope};
use crate::sim::fs::Shape;
use crate::sim::fs::entry::{boxed, err_at, give, write_entry};
use crate::stream::{
    FILL_ERR, FILL_NONE, Reader, Writer, agl_rt_reader_boxed, agl_rt_reader_package,
    agl_rt_writer_package,
};
use crate::sys::{bytes, put_str};
use core::ptr::null_mut;

/// The emitted helper writing `stream.File(fs.<variant>(field))` as
/// `stream.Error | Cancelled` to its last argument, taking the string
/// (`agl-llvm` `Helper::FileError`).
pub(crate) type MkErr = extern "C" fn(i32, *mut Str, *mut u8);

/// What a file stream is made with: `Cancelled` as `stream.Error |
/// Cancelled` (a writer's first of three), that type's size, the
/// stream's buffer size, and the error maker.
pub(crate) struct Stream {
    pub(crate) stopped: *const u8,
    pub(crate) eb: i64,
    pub(crate) size: i64,
    pub(crate) mkerr: MkErr,
}

/// A writer's three errors' retain and release.
pub(crate) struct SinkErrs {
    pub(crate) er: Drop,
    pub(crate) ed: Drop,
}

fn poller<'a>() -> &'a mut Poller {
    match poll::global() {
        Some(p) => p,
        None => internal(b"the host poller could not be made"),
    }
}

/// Starts `work` on a helper thread: its job.
fn submit(work: Work) -> u64 {
    let rec = job(work);
    match poller().submit(run_job, rec.cast()) {
        Some(j) => j,
        None => {
            drop_job(rec.cast());
            internal(b"no helper thread for a host job")
        }
    }
}

/// Parks the running task through `scope` at `site` until job `j` hands
/// back what it gave: `None` when `scope` was cancelled while it waited,
/// the job still running. A failed poller stops the run (INV-11).
fn park(j: u64, scope: *mut Scope, site: i32) -> Option<Done> {
    loop {
        let p = poller();
        if p.broken {
            internal(b"waiting on the host failed");
        }
        if let Some(rec) = p.take(j) {
            return match finish_job(rec) {
                Some(d) => Some(d),
                None => internal(b"a host job gave nothing"),
            };
        }
        block(Wait::Host(HostWait::Job(j)), scope, site);
        if blocked(scope) {
            return None;
        }
    }
}

/// Runs `work` as a job the task parks on; cut short, the job is
/// abandoned.
fn run(work: Work, scope: *mut Scope, site: i32) -> Option<Done> {
    let j = submit(work);
    let d = park(j, scope, site);
    if d.is_none() {
        poller().abandon(j, drop_job);
    }
    d
}

fn other() -> ! {
    internal(b"a host job gave another result")
}

/// `lens` and `path` copied for a job, which owns what it reads.
fn own(lens: Lens<'_>, path: &[u8]) -> (Option<Bytes>, bool, Bytes) {
    (lens.place.map(Bytes::of), lens.read_only, Bytes::of(path))
}

fn ok(out: *mut Str) -> i32 {
    put_str(out, null_mut(), 0);
    0
}

fn fail(f: Fault, out: *mut Str) -> i32 {
    give(out, f.field.as_slice());
    f.kind
}

fn cut(out: *mut Str) -> i32 {
    put_str(out, null_mut(), 0);
    CUT
}

fn done(r: Result<(), Fault>, out: *mut Str) -> i32 {
    match r {
        Ok(()) => ok(out),
        Err(f) => fail(f, out),
    }
}

pub(crate) fn read(
    lens: Lens<'_>,
    tok: *mut Scope,
    path: &[u8],
    text: bool,
    out: *mut Str,
    site: i32,
) -> i32 {
    let (place, read_only, path) = own(lens, path);
    let w = Work::Read {
        place,
        read_only,
        path,
    };
    match run(w, tok, site) {
        None => cut(out),
        Some(Done::Bytes(Ok(b))) => {
            if text && core::str::from_utf8(b.as_slice()).is_err() {
                return fail(failed(b"not UTF-8 text"), out);
            }
            give(out, b.as_slice());
            0
        }
        Some(Done::Bytes(Err(f))) => fail(f, out),
        Some(_) => other(),
    }
}

/// A whole-file write: staged in a job, published here.
pub(crate) fn write(
    lens: Lens<'_>,
    tok: *mut Scope,
    path: &[u8],
    data: &[u8],
    out: *mut Str,
    site: i32,
) -> i32 {
    let (place, read_only, p) = own(lens, path);
    let w = Work::Stage {
        place,
        read_only,
        path: p,
        data: Bytes::of(data),
    };
    match run(w, tok, site) {
        None => cut(out),
        Some(Done::Staged(Ok(s))) => done(s.publish(path), out),
        Some(Done::Staged(Err(f))) => fail(f, out),
        Some(_) => other(),
    }
}

pub(crate) fn list(
    lens: Lens<'_>,
    tok: *mut Scope,
    path: &[u8],
    slot: *mut *mut u8,
    shape: &Shape,
    out: *mut Str,
    site: i32,
) -> i32 {
    let (place, read_only, path) = own(lens, path);
    let w = Work::List {
        place,
        read_only,
        path,
    };
    let ls: Listing = match run(w, tok, site) {
        None => return cut(out),
        Some(Done::List(Ok(ls))) => ls,
        Some(Done::List(Err(f))) => return fail(f, out),
        Some(_) => other(),
    };
    let esize = shape.entry_size();
    let n = ls.items.len();
    let l = list::new(n, esize);
    for (i, it) in ls.items.as_slice().iter().enumerate() {
        let rec = list::at(l, esize, i);
        write_entry(rec, shape, ls.name(it), it.size, it.is_dir, it.modified);
    }
    list::set_len(l, n);
    // SAFETY: the emitted code passes a slot for the list.
    unsafe { slot.write(l) };
    ok(out)
}

pub(crate) fn stat(
    lens: Lens<'_>,
    tok: *mut Scope,
    path: &[u8],
    rec: *mut u8,
    shape: &Shape,
    out: *mut Str,
    site: i32,
) -> i32 {
    let (place, read_only, path) = own(lens, path);
    let w = Work::Stat {
        place,
        read_only,
        path,
    };
    match run(w, tok, site) {
        None => cut(out),
        Some(Done::Info(Ok(i))) => {
            write_entry(rec, shape, i.name.as_slice(), i.size, i.is_dir, i.modified);
            ok(out)
        }
        Some(Done::Info(Err(f))) => fail(f, out),
        Some(_) => other(),
    }
}

pub(crate) fn remove(lens: Lens<'_>, path: &[u8], out: *mut Str) -> i32 {
    done(super::remove(lens, path), out)
}

pub(crate) fn make_dir(lens: Lens<'_>, path: &[u8], out: *mut Str) -> i32 {
    done(super::make_dir(lens, path), out)
}

pub(crate) fn rename(lens: Lens<'_>, from: &[u8], to: &[u8], out: *mut Str) -> i32 {
    done(super::rename(lens, from, to), out)
}

// ---- file streams ----

/// A reader's source over a real file (design 846): its descriptor, or
/// the job that has it, which a `fill` cut short leaves for the next
/// (AR-19); bytes a job read past what its `fill` asked for; the path as
/// written. Its one error, `Cancelled`, follows it in its box.
struct HostIn {
    fd: Option<Fd>,
    pending: Option<u64>,
    spare: Bytes,
    shown: Bytes,
    eb: i64,
    mkerr: MkErr,
}

/// A writer's sink over a real file: its staged file, `None` once a drain
/// failed or was cut short, which unlinked it (ST-17); the path as
/// written. Its three errors (`Cancelled` first) follow it in its box.
struct HostOut {
    staged: Option<Staged>,
    shown: Bytes,
    eb: i64,
    errs: SinkErrs,
    mkerr: MkErr,
}

/// `stream.File(f)` built by `mk` into `err`, which takes it.
fn give_fault(mk: MkErr, f: Fault, err: *mut u8) -> i64 {
    let mut s = Str {
        ptr: null_mut(),
        off: 0,
        len: 0,
    };
    give(&mut s, f.field.as_slice());
    mk(f.kind, &mut s, err);
    FILL_ERR
}

/// Copies `Cancelled`, error 0 of the source or sink `head`, to `err`,
/// retained by `er` when given.
fn give_stopped<T>(head: *mut T, eb: i64, er: Drop, err: *mut u8) -> i64 {
    let n = usize::try_from(eb).unwrap_or(0);
    // SAFETY: `err` holds one error; error 0 follows `head` in its box.
    unsafe { core::ptr::copy_nonoverlapping(err_at(head, eb, 0), err, n) };
    if let Some(r) = er {
        r(err);
    }
    FILL_ERR
}

/// A reader's box went: a pending job is abandoned, whose drop closes the
/// descriptor; else the descriptor closes here.
extern "C" fn host_in_drop(b: *mut u8) {
    // SAFETY: the box `open` made; nothing uses its source after this.
    let head = unsafe { b.add(8).cast::<HostIn>().read() };
    if let Some(j) = head.pending {
        poller().abandon(j, drop_job);
    }
    drop(head);
}

/// A real file's `fill`: an io point in the running task's scope, then
/// bytes left over from the last job, else a job's read of up to `max`.
extern "C" fn host_fill(v: *mut u8, out: *mut Str, max: i64, err: *mut u8, site: i32) -> i64 {
    let f: *mut HostIn = v.cast();
    let scope = running_scope();
    // SAFETY: the reader's live source; no reference is held across the
    // park below.
    let eb = unsafe { (*f).eb };
    if agl_rt_io_point(scope) {
        return give_stopped(f, eb, None, err);
    }
    let max = usize::try_from(max).unwrap_or(0);
    // SAFETY: as above.
    unsafe {
        if !(*f).spare.is_empty() {
            let s = (*f).spare.as_slice();
            let n = max.min(s.len());
            give(out, s.get(..n).unwrap_or_default());
            (*f).spare = Bytes::of(s.get(n..).unwrap_or_default());
            return n as i64;
        }
    }
    // SAFETY: as above.
    let j = match unsafe { ((*f).pending.take(), (*f).fd.take()) } {
        (Some(j), _) => j,
        (None, Some(fd)) => submit(Work::Fill { fd, max }),
        (None, None) => internal(b"a file reader with no descriptor"),
    };
    match park(j, scope, site) {
        None => {
            // SAFETY: as above.
            unsafe { (*f).pending = Some(j) };
            give_stopped(f, eb, None, err)
        }
        Some(Done::Fill(fd, r)) => {
            // SAFETY: as above.
            unsafe { (*f).fd = Some(fd) };
            match r {
                Ok(b) if b.is_empty() => FILL_NONE,
                Ok(b) => {
                    let s = b.as_slice();
                    let n = max.min(s.len());
                    give(out, s.get(..n).unwrap_or_default());
                    // SAFETY: as above.
                    unsafe { (*f).spare = Bytes::of(s.get(n..).unwrap_or_default()) };
                    n as i64
                }
                // SAFETY: as above.
                Err(e) => unsafe { give_fault((*f).mkerr, fault(e, (*f).shown.as_slice()), err) },
            }
        }
        Some(_) => other(),
    }
}

/// `Fs.open` under the real `Io`: a reader over the file's descriptor,
/// opened in a job, to `rd`.
pub(crate) fn open(
    lens: Lens<'_>,
    tok: *mut Scope,
    path: &[u8],
    file: Stream,
    rd: *mut *mut Reader,
    out: *mut Str,
    site: i32,
) -> i32 {
    let (place, read_only, p) = own(lens, path);
    let w = Work::Open {
        place,
        read_only,
        path: p,
    };
    let fd = match run(w, tok, site) {
        None => return cut(out),
        Some(Done::Fd(Ok(fd))) => fd,
        Some(Done::Fd(Err(f))) => return fail(f, out),
        Some(_) => other(),
    };
    let head = HostIn {
        fd: Some(fd),
        pending: None,
        spare: Bytes::new(),
        shown: Bytes::of(path),
        eb: file.eb,
        mkerr: file.mkerr,
    };
    let b = boxed(head, file.stopped, 1, file.eb);
    let r = agl_rt_reader_package(b, Some(host_in_drop), file.size);
    agl_rt_reader_boxed(r, host_fill);
    // SAFETY: the emitted code passes a slot for the reader.
    unsafe { rd.write(r) };
    ok(out)
}

/// Releases what sink `o` holds: its errors, and its staged file, which is
/// unlinked unless published.
fn free_out(o: *mut HostOut) {
    // SAFETY: the writer's sink, which nothing uses after this.
    let head = unsafe { o.read() };
    if let Some(d) = head.errs.ed {
        for k in 0..3 {
            d(err_at(o, head.eb, k));
        }
    }
    drop(head);
}

/// A writer's box went unfinished: nothing is published (ST-1).
extern "C" fn host_out_drop(b: *mut u8) {
    free_out(b.wrapping_add(8).cast());
}

/// A real file's `drain`: an io point, then the bytes appended to the
/// staged file by a job. Refused at the io point, failed or cut short, the
/// staged file is unlinked at once (ST-17).
extern "C" fn host_drain(v: *mut u8, data: *const Str, err: *mut u8, site: i32) -> i64 {
    let o: *mut HostOut = v.cast();
    let scope = running_scope();
    // SAFETY: the writer's live sink; no reference is held across the
    // park below.
    let (eb, er) = unsafe { ((*o).eb, (*o).errs.er) };
    if agl_rt_io_point(scope) {
        // SAFETY: as above.
        unsafe { (*o).staged = None };
        return give_stopped(o, eb, er, err);
    }
    // SAFETY: as above.
    let Some(s) = (unsafe { (*o).staged.take() }) else {
        internal(b"a drain of a file writer whose file is gone")
    };
    let j = submit(Work::Drain {
        staged: s,
        data: Bytes::of(bytes(data)),
    });
    match park(j, scope, site) {
        None => {
            poller().abandon(j, drop_job);
            give_stopped(o, eb, er, err)
        }
        Some(Done::Drain(s, Ok(()))) => {
            // SAFETY: as above.
            unsafe { (*o).staged = Some(s) };
            0
        }
        Some(Done::Drain(s, Err(e))) => {
            drop(s);
            // SAFETY: as above.
            unsafe { give_fault((*o).mkerr, fault(e, (*o).shown.as_slice()), err) }
        }
        Some(_) => other(),
    }
}

/// A real file's `finish`, which takes the sink: an io point, then the
/// rename that publishes, here and never cut short (AR-31).
extern "C" fn host_finish(v: *mut u8, err: *mut u8, _site: i32) -> i64 {
    let o: *mut HostOut = v.cast();
    // SAFETY: the writer's live sink.
    let (eb, er) = unsafe { ((*o).eb, (*o).errs.er) };
    let code = if agl_rt_io_point(running_scope()) {
        give_stopped(o, eb, er, err)
    } else {
        // SAFETY: as above.
        match unsafe { (*o).staged.take() } {
            // SAFETY: as above.
            Some(s) => match s.publish(unsafe { (*o).shown.as_slice() }) {
                Ok(()) => 0,
                // SAFETY: as above.
                Err(f) => give_fault(unsafe { (*o).mkerr }, f, err),
            },
            None => internal(b"a finish of a file writer whose file is gone"),
        }
    };
    free_out(o);
    code
}

/// `Fs.create` under the real `Io`: once a job staged an empty temporary
/// file beside `path`, a writer over it, to `wr`. The call takes the
/// writer's three errors at `file.stopped`, releasing them when it fails.
// reason: an entry the emitted code calls with each operand a value.
#[allow(clippy::too_many_arguments)]
pub(crate) fn create(
    lens: Lens<'_>,
    tok: *mut Scope,
    path: &[u8],
    file: Stream,
    errs: SinkErrs,
    wr: *mut *mut Writer,
    out: *mut Str,
    site: i32,
) -> i32 {
    let (place, read_only, p) = own(lens, path);
    let w = Work::Stage {
        place,
        read_only,
        path: p,
        data: Bytes::new(),
    };
    let release = |errs: &SinkErrs| {
        if let Some(d) = errs.ed {
            let n = usize::try_from(file.eb).unwrap_or(0);
            for k in 0..3 {
                d(file.stopped.cast_mut().wrapping_add(k * n));
            }
        }
    };
    let staged = match run(w, tok, site) {
        None => {
            release(&errs);
            return cut(out);
        }
        Some(Done::Staged(Ok(s))) => s,
        Some(Done::Staged(Err(f))) => {
            release(&errs);
            return fail(f, out);
        }
        Some(_) => other(),
    };
    let (er, ed) = (errs.er, errs.ed);
    let head = HostOut {
        staged: Some(staged),
        shown: Bytes::of(path),
        eb: file.eb,
        errs,
        mkerr: file.mkerr,
    };
    let b = boxed(head, file.stopped, 3, file.eb);
    let w = agl_rt_writer_package(
        b,
        Some(host_out_drop),
        host_drain,
        host_finish,
        file.size,
        file.eb,
        er,
        ed,
    );
    // SAFETY: the emitted code passes a slot for the writer.
    unsafe { wr.write(w) };
    ok(out)
}
