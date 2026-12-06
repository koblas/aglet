//! `std.stream` on the simulated world (DOC-SPEC 13, "Streams"; 10,
//! "Resources"; design note 044). A reader, a writer and a memory source
//! live in `World::res`, and a program holds the index. A reader owns its
//! source and a buffer, and calls the source only when the buffer is
//! empty; a writer owns its sink and a buffer.
//!
//! Abandoning one is leaving its slot alone: every abandon action in the
//! simulation discards what was not committed and runs no package code
//! (decision ST-1). A file writer touches the file system only at
//! `finish` (ST-2).

use super::{Entry, arg, bytes, int, text, wrong};
use crate::eval::{Eval, Interp, Stop, fail, internal};
use crate::value::{Text, Value};
use agl_ir::{FuncId, IntTy, Loc, StreamImpl};
use std::sync::Arc;

/// The buffer a reader or a writer has unless `sized` says (ST-3).
const BUFFER: usize = 8192;

/// A std resource in the world.
#[derive(Debug)]
pub(crate) enum Res {
    Reader(Reader),
    Writer(Writer),
    Memory(Memory),
}

#[derive(Debug)]
pub(crate) struct Reader {
    src: Src,
    /// Bytes read from the source; those before `at` are consumed.
    buf: Vec<u8>,
    at: usize,
    size: usize,
}

#[derive(Debug)]
pub(crate) struct Writer {
    sink: Snk,
    buf: Vec<u8>,
    size: usize,
    /// The error of a drain that failed: the writer is broken, and every
    /// later call, `finish` included, gives it again (decision ST-17).
    broken: Option<Value>,
}

/// Bytes already held, read from `pos`.
#[derive(Debug)]
pub(crate) struct Memory {
    data: Arc<[u8]>,
    pos: usize,
}

#[derive(Debug)]
enum Src {
    /// A file as it was at `open`. Each refill runs in the running scope
    /// (ST-6).
    File(Memory),
    Memory(Memory),
    /// Another reader, by its index.
    Reader(u32),
    /// A package type's value and its `fill`.
    Package {
        value: Value,
        fill: FuncId,
    },
}

#[derive(Debug)]
enum Snk {
    /// A file to be published at `finish`: its canonical path, the path
    /// as written, and the bytes drained so far.
    File {
        at: String,
        shown: String,
        staged: Vec<u8>,
    },
    Writer(u32),
    Package {
        value: Value,
        drain: FuncId,
        finish: FuncId,
    },
}

/// The outcome of a stream operation: `Err` holds the program's error
/// value, a `stream.Error` or `Cancelled`.
type Got<T> = Eval<Result<T, Value>>;

impl Memory {
    fn take(&mut self, max: usize) -> Option<Vec<u8>> {
        let rest = self.data.get(self.pos..).unwrap_or_default();
        if rest.is_empty() {
            return None;
        }
        let n = rest.len().min(max);
        self.pos += n;
        Some(rest.get(..n).unwrap_or_default().to_vec())
    }
}

/// A reader over the file content `data`.
pub(crate) fn file_reader(i: &mut Interp<'_>, data: Arc<[u8]>) -> Value {
    let src = Src::File(Memory { data, pos: 0 });
    alloc(i, Res::Reader(Reader::over(src, BUFFER)))
}

/// A writer that publishes to canonical path `at` at `finish`.
pub(crate) fn file_writer(i: &mut Interp<'_>, at: String, shown: String) -> Value {
    let sink = Snk::File {
        at,
        shown,
        staged: Vec::new(),
    };
    alloc(i, Res::Writer(Writer::over(sink, BUFFER)))
}

fn alloc(i: &mut Interp<'_>, r: Res) -> Value {
    let id = u32::try_from(i.world.res.len()).unwrap_or(u32::MAX);
    i.world.res.push(Some(r));
    Value::Res(id)
}

pub(crate) fn index(args: &[Value], at: usize) -> Eval<u32> {
    match arg(args, at)? {
        Value::Res(id) => Ok(*id),
        _ => wrong(),
    }
}

/// Takes resource `id` out of its slot, for good or while it is used.
fn take(i: &mut Interp<'_>, id: u32) -> Eval<Res> {
    match i.world.res.get_mut(id as usize).and_then(Option::take) {
        Some(r) => Ok(r),
        None => internal("a stream that is finished or in use"),
    }
}

fn put(i: &mut Interp<'_>, id: u32, r: Res) {
    if let Some(slot) = i.world.res.get_mut(id as usize) {
        *slot = Some(r);
    }
}

/// Runs `f` on reader `id`, taken out of its slot so that a package
/// `fill` it calls can use other streams, and puts it back on every path.
fn with_reader<T>(
    i: &mut Interp<'_>,
    id: u32,
    f: impl FnOnce(&mut Interp<'_>, &mut Reader) -> Got<T>,
) -> Got<T> {
    let mut r = match take(i, id)? {
        Res::Reader(r) => r,
        other => {
            put(i, id, other);
            return wrong();
        }
    };
    let out = f(i, &mut r);
    put(i, id, Res::Reader(r));
    out
}

fn with_writer<T>(
    i: &mut Interp<'_>,
    id: u32,
    f: impl FnOnce(&mut Interp<'_>, &mut Writer) -> Got<T>,
) -> Got<T> {
    let mut w = match take(i, id)? {
        Res::Writer(w) => w,
        other => {
            put(i, id, other);
            return wrong();
        }
    };
    let out = f(i, &mut w);
    put(i, id, Res::Writer(w));
    out
}

/// A `stream.Error` value.
fn error(i: &Interp<'_>, variant: &str, fields: Vec<Value>) -> Eval<Value> {
    i.std_value("stream.Error", variant, fields)
}

/// The bare `Cancelled` a stream call gives in a cancelled scope.
fn cancelled(i: &Interp<'_>) -> Value {
    Value::data(i.prog().prelude.cancelled, Some(0), Vec::new())
}

fn failed(i: &Interp<'_>, reason: &str) -> Eval<Value> {
    error(i, "Failed", vec![Value::string(reason)])
}

/// An argument of refinement `ty` that is out of its range: refinements
/// are not checked at run time yet (#106), so the test ends as not built.
fn unchecked<T>(ty: &str, n: i128, loc: Loc) -> Eval<T> {
    fail(
        Stop::Unsupported(format!(
            "not built yet in the bootstrap interpreter: refinement checks at run time; a `{ty}` argument is {n} (#106)"
        )),
        loc,
    )
}

/// A count argument typed `Positive`.
fn positive(args: &[Value], at: usize, loc: Loc) -> Eval<usize> {
    let (n, _) = int(args, at)?;
    if n < 1 {
        return unchecked("Positive", n, loc);
    }
    Ok(usize::try_from(n).unwrap_or(usize::MAX))
}

fn some_bytes(i: &Interp<'_>, b: Option<Vec<u8>>) -> Value {
    i.option(b.map(|b| Value::Bytes(Text::new(b))))
}

fn count(n: usize) -> Value {
    Value::Int(i128::try_from(n).unwrap_or(i128::MAX), IntTy::Int)
}

/// `Ok(v)` or `Err(e)` as the program's `Result`.
fn done(i: &Interp<'_>, r: Result<Value, Value>) -> Eval<Value> {
    Ok(i.result(r))
}

/// One line of reader `id`, split as `lines` splits (ST-7): `None` at
/// the end; `Err` holds a `stream.Error` or `Cancelled`.
pub(crate) fn read_line(i: &mut Interp<'_>, id: u32, loc: Loc) -> Got<Option<Value>> {
    let r = with_reader(i, id, |i, r| r.until(i, Some(b'\n'), usize::MAX, loc))?;
    Ok(match r {
        Ok(Some(mut b)) => {
            if b.last() == Some(&b'\n') {
                b.pop();
                if b.last() == Some(&b'\r') {
                    b.pop();
                }
            }
            match String::from_utf8(b) {
                Ok(s) => Ok(Some(Value::string(&s))),
                Err(_) => Err(failed(i, "not UTF-8 text")?),
            }
        }
        Ok(None) => Ok(None),
        Err(e) => Err(e),
    })
}

/// What one `read(max)` of reader `id` gives, as `Bytes`.
pub(crate) fn read_chunk(i: &mut Interp<'_>, id: u32, max: usize, loc: Loc) -> Got<Option<Value>> {
    let r = with_reader(i, id, |i, r| r.read(i, max, loc))?;
    Ok(r.map(|b| b.map(|b| Value::Bytes(Text::new(b)))))
}

/// Closes reader `id`. Closing a reader over a reader closes the inner
/// one too: the outer owns it.
pub(crate) fn close_reader(i: &mut Interp<'_>, id: u32) -> Eval<()> {
    let mut id = id;
    while let Res::Reader(Reader {
        src: Src::Reader(inner),
        ..
    }) = take(i, id)?
    {
        id = inner;
    }
    Ok(())
}

// ---- sources ----

impl Src {
    /// Up to `max` bytes from the source, `None` at its end.
    fn fill(&mut self, i: &mut Interp<'_>, max: usize, loc: Loc) -> Got<Option<Vec<u8>>> {
        match self {
            Src::File(mem) => {
                if i.io_point(i.scope, loc)? {
                    return Ok(Err(cancelled(i)));
                }
                Ok(Ok(mem.take(max)))
            }
            Src::Memory(m) => Ok(Ok(m.take(max))),
            Src::Reader(id) => with_reader(i, *id, |i, r| r.read(i, max, loc)),
            Src::Package { value, fill } => {
                let me = std::mem::take(value);
                let args = vec![me, Value::Bytes(Text::new(Vec::new())), count(max)];
                let (got, mut finals) = i.call_out(*fill, args, loc)?;
                let mut finals = finals.drain(..);
                if let Some(Some(me)) = finals.next() {
                    *value = me;
                }
                let buffer = match finals.next() {
                    Some(Some(Value::Bytes(ref b))) => b.bytes().to_vec(),
                    _ => Vec::new(),
                };
                package_fill(i, got, buffer, max)
            }
        }
    }
}

/// What a package `fill` gave: its buffer when it says `Some`, which must
/// hold between one and `max` bytes (decision ST-5).
fn package_fill(i: &Interp<'_>, got: Value, buffer: Vec<u8>, max: usize) -> Got<Option<Vec<u8>>> {
    let Value::Data(d) = &got else {
        return wrong();
    };
    let inner = d.fields.first().cloned().unwrap_or_default();
    if d.variant != Some(0) {
        return Ok(Err(inner));
    }
    let Value::Data(o) = &inner else {
        return wrong();
    };
    if o.variant != Some(0) {
        return Ok(Ok(None));
    }
    if buffer.is_empty() || buffer.len() > max {
        return Ok(Err(failed(i, "fill broke its contract")?));
    }
    Ok(Ok(Some(buffer)))
}

impl Reader {
    fn over(src: Src, size: usize) -> Reader {
        Reader {
            src,
            buf: Vec::new(),
            at: 0,
            size,
        }
    }

    fn buffered(&self) -> &[u8] {
        self.buf.get(self.at..).unwrap_or_default()
    }

    fn consume(&mut self, n: usize) -> Vec<u8> {
        let end = (self.at + n).min(self.buf.len());
        let out = self.buf.get(self.at..end).unwrap_or_default().to_vec();
        self.at = end;
        out
    }

    /// Refills the empty buffer with up to its size: `false` at the end.
    fn refill(&mut self, i: &mut Interp<'_>, loc: Loc) -> Got<bool> {
        if !self.buffered().is_empty() {
            return Ok(Ok(true));
        }
        Ok(match self.src.fill(i, self.size, loc)? {
            Ok(Some(b)) => {
                self.buf = b;
                self.at = 0;
                Ok(true)
            }
            Ok(None) => Ok(false),
            Err(e) => Err(e),
        })
    }

    /// Up to `max` bytes: what the buffer holds, or a refill. A read at
    /// least as large as the buffer, with the buffer empty, goes to the
    /// source directly (ST-3).
    fn read(&mut self, i: &mut Interp<'_>, max: usize, loc: Loc) -> Got<Option<Vec<u8>>> {
        if self.buffered().is_empty() && max >= self.size {
            return self.src.fill(i, max, loc);
        }
        match self.refill(i, loc)? {
            Ok(true) => Ok(Ok(Some(self.consume(max)))),
            Ok(false) => Ok(Ok(None)),
            Err(e) => Ok(Err(e)),
        }
    }

    /// Makes the buffer hold at least `want` unread bytes, or all that
    /// is left: the count it holds.
    fn top_up(&mut self, i: &mut Interp<'_>, want: usize, loc: Loc) -> Got<usize> {
        if self.at > 0 {
            self.buf.drain(..self.at);
            self.at = 0;
        }
        while self.buf.len() < want {
            match self
                .src
                .fill(i, self.size.max(want - self.buf.len()), loc)?
            {
                Ok(Some(b)) => {
                    i.reserve(self.buf.len().saturating_add(b.len()), 1, loc)?;
                    self.buf.extend_from_slice(&b);
                }
                Ok(None) => break,
                Err(e) => return Ok(Err(e)),
            }
        }
        Ok(Ok(self.buf.len()))
    }

    /// Bytes up to and including `delimiter`, at most `max` of them (ST-8).
    fn until(
        &mut self,
        i: &mut Interp<'_>,
        delimiter: Option<u8>,
        max: usize,
        loc: Loc,
    ) -> Got<Option<Vec<u8>>> {
        let mut out: Vec<u8> = Vec::new();
        loop {
            match self.refill(i, loc)? {
                Ok(true) => {}
                Ok(false) => return Ok(Ok((!out.is_empty()).then_some(out))),
                Err(e) => return Ok(Err(e)),
            }
            let room = max - out.len();
            let have = self.buffered();
            let cut = delimiter.and_then(|d| have.iter().position(|b| *b == d));
            let (n, found) = match cut {
                Some(p) if p < room => (p + 1, true),
                _ => (have.len().min(room), false),
            };
            i.reserve(out.len().saturating_add(n), 1, loc)?;
            out.extend(self.consume(n));
            if found || out.len() >= max {
                return Ok(Ok(Some(out)));
            }
        }
    }

    /// Everything to the end; more than `max` bytes is an error (ST-9).
    fn all(&mut self, i: &mut Interp<'_>, max: usize, loc: Loc) -> Got<Vec<u8>> {
        let mut out: Vec<u8> = Vec::new();
        loop {
            match self.read(i, self.size, loc)? {
                Ok(Some(b)) => {
                    i.reserve(out.len().saturating_add(b.len()), 1, loc)?;
                    out.extend(b);
                    if out.len() > max {
                        return Ok(Err(failed(i, &format!("more than {max} bytes"))?));
                    }
                }
                Ok(None) => return Ok(Ok(out)),
                Err(e) => return Ok(Err(e)),
            }
        }
    }
}

// ---- sinks ----

impl Snk {
    fn drain(&mut self, i: &mut Interp<'_>, data: Vec<u8>, loc: Loc) -> Got<()> {
        match self {
            Snk::File { staged, .. } => {
                if i.io_point(i.scope, loc)? {
                    return Ok(Err(cancelled(i)));
                }
                i.reserve(staged.len().saturating_add(data.len()), 1, loc)?;
                staged.extend(data);
                Ok(Ok(()))
            }
            Snk::Writer(id) => with_writer(i, *id, |i, w| w.write(i, data, loc)),
            Snk::Package { value, drain, .. } => {
                let me = std::mem::take(value);
                let args = vec![me, Value::Bytes(Text::new(data))];
                let (got, finals) = i.call_out(*drain, args, loc)?;
                if let Some(Some(me)) = finals.into_iter().next() {
                    *value = me;
                }
                unit_result(got)
            }
        }
    }

    fn finish(self, i: &mut Interp<'_>, loc: Loc) -> Got<()> {
        match self {
            Snk::File { at, shown, staged } => {
                if i.io_point(i.scope, loc)? {
                    return Ok(Err(cancelled(i)));
                }
                match super::fs::publish_bytes(i, at, &shown, Arc::from(staged))? {
                    Ok(()) => Ok(Ok(())),
                    Err(cause) => Ok(Err(error(i, "File", vec![cause])?)),
                }
            }
            Snk::Writer(id) => match take(i, id)? {
                Res::Writer(w) => w.finish(i, loc),
                _ => wrong(),
            },
            Snk::Package { value, finish, .. } => {
                let got = i.call_out(finish, vec![value], loc)?.0;
                unit_result(got)
            }
        }
    }
}

/// A package's `Result<(), E>` as an outcome.
fn unit_result(got: Value) -> Got<()> {
    let Value::Data(d) = &got else {
        return wrong();
    };
    if d.variant == Some(0) {
        Ok(Ok(()))
    } else {
        Ok(Err(d.fields.first().cloned().unwrap_or_default()))
    }
}

impl Writer {
    fn over(sink: Snk, size: usize) -> Writer {
        Writer {
            sink,
            buf: Vec::new(),
            size,
            broken: None,
        }
    }

    /// Drains `data`, and breaks the writer when that fails.
    fn drain(&mut self, i: &mut Interp<'_>, data: Vec<u8>, loc: Loc) -> Got<()> {
        if let Some(e) = &self.broken {
            return Ok(Err(e.clone()));
        }
        let r = self.sink.drain(i, data, loc)?;
        if let Err(e) = &r {
            self.broken = Some(e.clone());
        }
        Ok(r)
    }

    /// Buffers `data`, draining the buffer when it would pass its size; a
    /// write at least as large as the buffer is drained directly (ST-3).
    fn write(&mut self, i: &mut Interp<'_>, data: Vec<u8>, loc: Loc) -> Got<()> {
        if let Some(e) = &self.broken {
            return Ok(Err(e.clone()));
        }
        if self.buf.len().saturating_add(data.len()) > self.size {
            if let Err(e) = self.flush(i, loc)? {
                return Ok(Err(e));
            }
            if data.len() >= self.size {
                return self.drain(i, data, loc);
            }
        }
        i.reserve(self.buf.len().saturating_add(data.len()), 1, loc)?;
        self.buf.extend(data);
        Ok(Ok(()))
    }

    fn flush(&mut self, i: &mut Interp<'_>, loc: Loc) -> Got<()> {
        if let Some(e) = &self.broken {
            return Ok(Err(e.clone()));
        }
        if self.buf.is_empty() {
            return Ok(Ok(()));
        }
        let data = std::mem::take(&mut self.buf);
        self.drain(i, data, loc)
    }

    /// Flushes, then finishes the sink.
    fn finish(mut self, i: &mut Interp<'_>, loc: Loc) -> Got<()> {
        if let Err(e) = self.flush(i, loc)? {
            return Ok(Err(e));
        }
        self.sink.finish(i, loc)
    }
}

// ---- natives ----

fn unit(i: &Interp<'_>, r: Result<(), Value>) -> Eval<Value> {
    done(i, r.map(|()| Value::Unit))
}

fn bytes_out(i: &Interp<'_>, r: Result<Vec<u8>, Value>) -> Eval<Value> {
    done(i, r.map(|b| Value::Bytes(Text::new(b))))
}

fn maybe_bytes(i: &Interp<'_>, r: Result<Option<Vec<u8>>, Value>) -> Eval<Value> {
    let r = r.map(|b| some_bytes(i, b));
    done(i, r)
}

/// `read_into` and `fill`: the bytes replace the buffer's contents, and
/// the count is the result (ST-4).
fn into_buffer(i: &Interp<'_>, a: &mut [Value], r: Result<Option<Vec<u8>>, Value>) -> Eval<Value> {
    match r {
        Ok(got) => {
            let n = got.as_ref().map(Vec::len);
            if let Some(slot) = a.get_mut(1) {
                *slot = Value::Bytes(Text::new(got.unwrap_or_default()));
            }
            let v = i.option(n.map(count));
            done(i, Ok(v))
        }
        Err(e) => done(i, Err(e)),
    }
}

/// `Reader.read_into` and `Reader.fill`, its impl line: the same read.
fn read_into(i: &mut Interp<'_>, _: &str, a: &mut [Value], loc: Loc) -> Eval<Value> {
    let max = positive(a, 2, loc)?;
    let r = with_reader(i, index(a, 0)?, |i, r| r.read(i, max, loc))?;
    into_buffer(i, a, r)
}

/// `Writer.write` and `Writer.drain`, its impl line: the same write.
fn write(i: &mut Interp<'_>, _: &str, a: &mut [Value], loc: Loc) -> Eval<Value> {
    let data = bytes(a, 1)?.bytes().to_vec();
    let r = with_writer(i, index(a, 0)?, |i, w| w.write(i, data, loc))?;
    unit(i, r)
}

/// The source a reader is made over: a std one by its value, a package
/// one with the `fill` lowering chose.
fn source(i: &mut Interp<'_>, v: &Value) -> Eval<Src> {
    match v {
        Value::Res(id) => match take(i, *id)? {
            Res::Memory(m) => Ok(Src::Memory(m)),
            r @ Res::Reader(_) => {
                put(i, *id, r);
                Ok(Src::Reader(*id))
            }
            r @ Res::Writer(_) => {
                put(i, *id, r);
                wrong()
            }
        },
        Value::Data(_) => match i.stream {
            Some(StreamImpl::Source { fill }) => Ok(Src::Package {
                value: v.clone(),
                fill,
            }),
            _ => internal("a package source with no `fill`"),
        },
        _ => wrong(),
    }
}

fn sink(i: &mut Interp<'_>, v: &Value) -> Eval<Snk> {
    match v {
        Value::Res(id) => match i.world.res.get(*id as usize) {
            Some(Some(Res::Writer(_))) => Ok(Snk::Writer(*id)),
            _ => wrong(),
        },
        Value::Data(_) => match i.stream {
            Some(StreamImpl::Sink { drain, finish }) => Ok(Snk::Package {
                value: v.clone(),
                drain,
                finish,
            }),
            _ => internal("a package sink with no `drain`"),
        },
        _ => wrong(),
    }
}

/// A `Byte` argument.
fn delimiter(args: &[Value], at: usize, loc: Loc) -> Eval<u8> {
    let (n, _) = int(args, at)?;
    u8::try_from(n).or_else(|_| unchecked("Byte", n, loc))
}

pub(super) const ENTRIES: &[Entry] = &[
    Entry(&["stream"], "memory", |i, _, a, _| {
        let data: Arc<[u8]> = Arc::from(bytes(a, 0)?.bytes());
        Ok(alloc(i, Res::Memory(Memory { data, pos: 0 })))
    }),
    Entry(&["Memory"], "fill", |i, _, a, loc| {
        let id = index(a, 0)?;
        let max = positive(a, 2, loc)?;
        let got = match i.world.res.get_mut(id as usize) {
            Some(Some(Res::Memory(m))) => m.take(max),
            _ => return wrong(),
        };
        into_buffer(i, a, Ok(got))
    }),
    Entry(&["Reader"], "over", |i, _, a, _| {
        let src = source(i, arg(a, 0)?)?;
        Ok(alloc(i, Res::Reader(Reader::over(src, BUFFER))))
    }),
    Entry(&["Reader"], "sized", |i, _, a, loc| {
        let size = positive(a, 1, loc)?;
        let src = source(i, arg(a, 0)?)?;
        Ok(alloc(i, Res::Reader(Reader::over(src, size))))
    }),
    Entry(&["Reader"], "read", |i, _, a, loc| {
        let max = positive(a, 1, loc)?;
        let r = with_reader(i, index(a, 0)?, |i, r| r.read(i, max, loc))?;
        maybe_bytes(i, r)
    }),
    Entry(&["Reader"], "read_into", read_into),
    Entry(&["Reader"], "fill", read_into),
    Entry(&["Reader"], "read_exact", |i, _, a, loc| {
        let want = positive(a, 1, loc)?;
        let r = with_reader(i, index(a, 0)?, |i, r| {
            let have = match r.top_up(i, want, loc)? {
                Ok(n) => n,
                Err(e) => return Ok(Err(e)),
            };
            if have < want {
                r.consume(have);
                return Ok(Err(error(i, "Ended", Vec::new())?));
            }
            Ok(Ok(r.consume(want)))
        })?;
        bytes_out(i, r)
    }),
    Entry(&["Reader"], "read_line", |i, _, a, loc| {
        let line = read_line(i, index(a, 0)?, loc)?;
        let line = line.map(|l| i.option(l));
        done(i, line)
    }),
    Entry(&["Reader"], "read_until", |i, _, a, loc| {
        let d = delimiter(a, 1, loc)?;
        let max = positive(a, 2, loc)?;
        let r = with_reader(i, index(a, 0)?, |i, r| r.until(i, Some(d), max, loc))?;
        maybe_bytes(i, r)
    }),
    Entry(&["Reader"], "read_all", |i, _, a, loc| {
        let max = positive(a, 1, loc)?;
        let r = with_reader(i, index(a, 0)?, |i, r| r.all(i, max, loc))?;
        bytes_out(i, r)
    }),
    Entry(&["Reader"], "peek", |i, _, a, loc| {
        let want = positive(a, 1, loc)?;
        let r = with_reader(i, index(a, 0)?, |i, r| {
            Ok(match r.top_up(i, want, loc)? {
                Ok(n) => Ok(r.buffered().get(..n.min(want)).unwrap_or_default().to_vec()),
                Err(e) => Err(e),
            })
        })?;
        bytes_out(i, r)
    }),
    Entry(&["Reader"], "copy_to", |i, _, a, loc| {
        let from = index(a, 0)?;
        let to = index(a, 1)?;
        let mut total = 0usize;
        loop {
            let chunk = match with_reader(i, from, |i, r| r.read(i, BUFFER, loc))? {
                Ok(Some(b)) => b,
                Ok(None) => return done(i, Ok(count(total))),
                Err(e) => return done(i, Err(e)),
            };
            total = total.saturating_add(chunk.len());
            if let Err(e) = with_writer(i, to, |i, w| w.write(i, chunk, loc))? {
                return done(i, Err(e));
            }
        }
    }),
    // At run time a boxed stream is the stream: only its type is hidden.
    Entry(&["Reader", "Writer"], "boxed", |_, _, a, _| {
        arg(a, 0).cloned()
    }),
    Entry(&["Reader"], "close", |i, _, a, _| {
        close_reader(i, index(a, 0)?)?;
        Ok(Value::Unit)
    }),
    Entry(&["Writer"], "over", |i, _, a, _| {
        let sink = sink(i, arg(a, 0)?)?;
        Ok(alloc(i, Res::Writer(Writer::over(sink, BUFFER))))
    }),
    Entry(&["Writer"], "write", write),
    Entry(&["Writer"], "drain", write),
    Entry(&["Writer"], "write_string", |i, _, a, loc| {
        let data = text(a, 1)?.bytes().to_vec();
        let r = with_writer(i, index(a, 0)?, |i, w| w.write(i, data, loc))?;
        unit(i, r)
    }),
    Entry(&["Writer"], "flush", |i, _, a, loc| {
        let r = with_writer(i, index(a, 0)?, |i, w| w.flush(i, loc))?;
        unit(i, r)
    }),
    Entry(&["Writer"], "finish", |i, _, a, loc| {
        let r = match take(i, index(a, 0)?)? {
            Res::Writer(w) => w.finish(i, loc)?,
            _ => return wrong(),
        };
        unit(i, r)
    }),
];
