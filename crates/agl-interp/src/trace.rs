//! Return traces (DOC-SPEC 9, "Return traces"; design 054).
//!
//! Every `Err` carries a list of the positions where it began and each
//! point that passed it up. The trace rides on the `Err`'s [`Data`] beside
//! its fields, so `==`, ordering, `string.debug`, `Show` and the codecs,
//! which read only the fields, never see it: a program cannot observe it.

use crate::counted::Counted;
use crate::value::{Data, Value};
use agl_ir::{Loc, Program};
use std::sync::atomic::{AtomicUsize, Ordering};

/// How many positions a trace keeps; later ones are only counted.
pub(crate) const KEPT: usize = 16;

/// The heap bytes of every live trace. DOC-SPEC 9: recording a trace
/// never allocates, so the heap limit leaves these bytes out
/// ([`crate::limits::heap_now`], decision TR-8).
static LIVE: AtomicUsize = AtomicUsize::new(0);

/// The heap bytes one trace holds: its `Arc` (two counts and the
/// `Trace`) and its sites, reserved in full when it is made so they never
/// grow.
pub(crate) const COST: usize =
    2 * size_of::<usize>() + size_of::<Trace>() + KEPT * size_of::<Site>();

/// The heap bytes the live traces hold.
pub(crate) fn live_bytes() -> usize {
    LIVE.load(Ordering::Relaxed)
}

/// The positions an `Err` went through, origin first. It always lives in
/// an `Arc`, which [`COST`] counts. Its fields are private so every trace
/// is made through `Default`, which counts it, as `Drop` uncounts it.
#[derive(Debug)]
pub(crate) struct Trace {
    sites: Vec<Site>,
    /// The positions after the first [`KEPT`], counted only.
    dropped: u32,
}

impl Default for Trace {
    fn default() -> Self {
        LIVE.fetch_add(COST, Ordering::Relaxed);
        Trace {
            sites: Vec::with_capacity(KEPT),
            dropped: 0,
        }
    }
}

impl Clone for Trace {
    fn clone(&self) -> Self {
        let mut t = Trace::default();
        t.sites.extend_from_slice(&self.sites);
        t.dropped = self.dropped;
        t
    }
}

impl Drop for Trace {
    fn drop(&mut self) {
        LIVE.fetch_sub(COST, Ordering::Relaxed);
    }
}

impl Trace {
    /// The kept positions, origin first.
    pub(crate) fn sites(&self) -> &[Site] {
        &self.sites
    }

    /// How many positions after the first [`KEPT`] were only counted.
    pub(crate) fn dropped(&self) -> u32 {
        self.dropped
    }

    fn push(&mut self, site: Site) {
        if self.sites.len() < KEPT {
            self.sites.push(site);
        } else {
            self.dropped = self.dropped.saturating_add(1);
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Site {
    pub(crate) loc: Loc,
    pub(crate) what: SiteKind,
}

/// What recorded a position: the label a report prints for it.
#[derive(Clone, Copy, Debug)]
pub(crate) enum SiteKind {
    /// An `Err(...)` written in source, or `Err` called as a value.
    Err,
    /// A `?` that passed the error up.
    Try,
    /// A std member, by its index in [`Program::std`].
    Std(u32),
    /// A runtime operation that is no std member: `select`, and the
    /// reading task of `Group.lines` or `Group.chunks`.
    Named(&'static str),
}

impl SiteKind {
    pub(crate) fn label(self, prog: &Program) -> String {
        match self {
            SiteKind::Err => "Err(…)".into(),
            SiteKind::Try => "?".into(),
            SiteKind::Named(name) => name.into(),
            SiteKind::Std(op) => prog
                .std
                .get(op as usize)
                .map_or_else(|| "?".into(), |r| r.name.clone()),
        }
    }
}

/// The `Err` data of `v`, when `v` is the prelude `Result`'s `Err`.
fn err_data<'v>(prog: &Program, v: &'v Value) -> Option<&'v Data> {
    match v {
        Value::Data(d) if d.ty == prog.prelude.result && d.variant == Some(1) => Some(d),
        _ => None,
    }
}

/// `v`'s trace, when it is an `Err` that has one.
pub(crate) fn of<'v>(prog: &Program, v: &'v Value) -> Option<&'v Counted<Trace>> {
    err_data(prog, v).and_then(|d| d.trace.as_ref())
}

/// Appends `site` to the trace of `v`, an `Err`; starts one when it has
/// none. Any other value is returned unchanged.
pub(crate) fn append(prog: &Program, mut v: Value, site: Site) -> Value {
    if err_data(prog, &v).is_none() {
        return v;
    }
    if let Value::Data(d) = &mut v {
        let t = &mut d.write().trace;
        t.get_or_insert_with(|| Counted::new(Trace::default()))
            .write()
            .push(site);
    }
    v
}

/// `v` with `base`'s positions, then `site`: an `Err(...)` that continues
/// a matched error, or `map_err`. Any value but an `Err` is unchanged.
pub(crate) fn continue_from(
    prog: &Program,
    mut v: Value,
    base: Option<&Trace>,
    site: Site,
) -> Value {
    if err_data(prog, &v).is_none() {
        return v;
    }
    if let Value::Data(d) = &mut v {
        let mut t = base.cloned().unwrap_or_default();
        t.push(site);
        d.write().trace = Some(Counted::new(t));
    }
    v
}

/// Starts a trace at `site` on `v` when it is an `Err` with none yet: what
/// a std member returns (DOC-SPEC 9: "any operation the runtime
/// implements"). An `Err` passed through keeps the trace it has.
pub(crate) fn start_if_missing(prog: &Program, v: Value, site: Site) -> Value {
    match err_data(prog, &v) {
        Some(d) if d.trace.is_none() => append(prog, v, site),
        _ => v,
    }
}

/// What a `Pat::Traced` slot holds: an `Err` with no fields and `v`'s
/// trace, so the slot keeps no resource alive; `()` when `v` has none.
pub(crate) fn carrier(prog: &Program, v: &Value) -> Value {
    match err_data(prog, v) {
        Some(d) if d.trace.is_some() => Value::Data(Counted::new(Data {
            ty: d.ty,
            targs: 0,
            variant: Some(1),
            fields: Vec::new(),
            trace: d.trace.clone(),
        })),
        _ => Value::Unit,
    }
}
