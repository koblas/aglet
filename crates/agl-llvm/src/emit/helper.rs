//! Per-type helpers the runtime and the emitted code call through a
//! pointer (design 713): `retain` (BK-15's count rule), structural `eq`
//! (`agl-interp`'s value equality) and `cmp` (the order a std member
//! sorts by: the built-in total order, or a package `cmp`).
//!
//! Helper `k` is `@h<k>`, queued on first use and emitted once:
//! - retain: `void (ptr value)`, adds an owner to each counted buffer the
//!   value holds directly (a list's elements are its own).
//! - eq: `i1 (ptr a, ptr b)`.
//! - cmp: `i32 (ptr ctx, ptr a, ptr b)`, negative, zero or positive. For a
//!   package `cmp`, `ctx` is the location index of the member that
//!   orders, its frame's call site, as `agl-interp`'s `order` opens it.
//!   A cmp reads only the value at the start of what `a` and `b` point
//!   to, so it also orders `(key, item)` pairs by their key.

use super::{Fn, Module, R, V, closure::FN_LTY, has_param, no, record_names, table, tree};
use agl_ir::{OrdBy, Shape, ValTy};
use std::fmt::Write as _;

/// Where a tree node's entry starts: `agl-rt`'s `tree.rs` lays
/// a node out as `{ count, left, right, height, size, entry }`, and its
/// test `the_entry_starts_where_the_emitted_node_drop_reads_it` pins it.
pub(super) const NODE_ENTRY: u64 = 40;

/// The signature of [`Helper::Eq`] and [`Helper::SameKey`], which the
/// runtime calls too: its `bool` is a whole register, so `zeroext`.
const SAME_SIG: &str = "zeroext i1 @h{k}(ptr %a, ptr %b)";

/// The fields of a value, each a pointer and its type, per variant; and
/// where the tag is, for a sum or union.
pub(super) type Parts = (Option<String>, Vec<Vec<(String, ValTy)>>);

/// What a helper computes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Helper {
    Retain,
    /// `void (ptr value)`: the inverse of `Retain`, drops an owner of each
    /// counted buffer the value holds directly (design 714).
    Release,
    /// `void (ptr object)`: what a `List`, `Map`, `Set` or tree buffer of
    /// the type holds, released before the runtime frees it.
    Drop,
    /// `void (ptr node)`: what a node of a tree or a `Heap` holds.
    NodeDrop,
    /// `void (ptr env)`: a closure environment's captures, the tuple type
    /// at byte 16, after the count and this function.
    EnvDrop,
    /// `void (ptr env)`: the environment `{ i64 count, ptr drop, i8 taken,
    /// captures… }` of a literal that takes a resource, the captures the
    /// tuple type's elements. Bit `i` of the mask marks capture `i` as
    /// taken: released only while `taken` is 0, the literal never called,
    /// newest first; the others always (design 729).
    TakenEnvDrop(u64),
    /// `void (ptr box)`: a box `{ count, payload }`'s payload of the type.
    BoxDrop,
    Eq,
    /// `i64 (ptr value, i64 seed)`: a hash that is one for two values `Eq`
    /// calls equal ([`Fn::hash_body`]; designs 939 and 962).
    Hash,
    /// `i1 (ptr entry, ptr key)`: whether the key of a live entry of a
    /// `collections.Lru`, the type an entry's, equals `key`
    /// ([`Fn::same_key_body`]; design 939).
    SameKey,
    Cmp(OrdBy),
    /// `i64 (ptr value, ptr out, i64 max, ptr err, i32 site)`: the fill
    /// thunk of a package source type, its `fill` the function
    /// ([`Fn::fill_body`]).
    Fill(agl_ir::FuncId),
    /// `i64 (ptr value, ptr data, ptr err, i32 site)`: the drain thunk of
    /// a package sink type, its `drain` the function ([`Fn::sink_body`]).
    Drain(agl_ir::FuncId),
    /// `i64 (ptr value, ptr err, i32 site)`: the finish thunk of a
    /// package sink type, its `finish` the function, which takes the value
    /// ([`Fn::sink_body`]).
    Finish(agl_ir::FuncId),
    /// `i32 (ptr task, ptr func, ptr env, ptr slot)`: the entry of the
    /// task `g.chunks` (true) or `g.lines` (false) starts, the type its
    /// messages, calling the `fill` of the reader's innermost package
    /// source, if any, directly ([`Fn::pump_body`]).
    Pump(bool, Option<agl_ir::FuncId>),
    /// `ptr (ptr env, i32 site, take src[, i64 size])`, the type its
    /// function type: std maker `Reader.over`, `Reader.sized` (`sized`)
    /// or `Writer.over` (`writer`) as a value, over package stream
    /// `stream` if any ([`Fn::maker_body`]; BK-55).
    Maker {
        writer: bool,
        sized: bool,
        stream: Option<agl_ir::StreamImpl>,
    },
    /// `ret (ptr env, i32 site, params…)`, the type its function type:
    /// std member `op` as a value, its direct call over the parameters
    /// ([`Fn::value_body`]; BK-63).
    StdValue {
        op: u32,
        ord: Option<OrdBy>,
        codec: Option<agl_ir::CodecId>,
        stream: Option<agl_ir::StreamImpl>,
        overflow: agl_ir::Overflow,
    },
    /// As [`Helper::StdValue`], for a constructor with one field.
    CtorValue {
        ty: agl_ir::TypeId,
        targs: agl_ir::TypeArgs,
        variant: Option<u32>,
    },
    /// `void (ptr w, ptr value)`: writes the value to `agl-rt`'s JSON
    /// writer by the codec ([`Fn::json_enc_body`]; design 803).
    JsonEnc(agl_ir::CodecId),
    /// `i1 (ptr doc, i64 node, ptr err, ptr out, i32 site)`: decodes a
    /// node of `agl-rt`'s JSON document into `out` by the codec, or fills
    /// `err` and gives false ([`Fn::json_dec_body`]; design 803).
    JsonDec(agl_ir::CodecId),
    /// As [`Helper::JsonDec`], for `json.Value` with no codec (`parse`).
    JsonValue,
    /// `void (i32 variant, ptr field, ptr out)`, the type `stream.Error |
    /// Cancelled`: writes `stream.File(fs.<variant>(field))` to `out`,
    /// taking the string at `field`; `variant` numbered as `agl-rt`'s
    /// outcomes, 1 to 4 ([`Fn::file_error_body`]; design 846).
    FileError,
    /// `i64 (ptr call, ptr turn, i64 from, i64 to)`: runs a chunk of the
    /// items of a `par_map`, the type that of its function, for the runtime
    /// ([`Fn::par_run_body`]; design 997).
    ParRun,
    /// As [`Helper::ParRun`], which calls it, but a trap goes on out of it
    /// ([`Fn::par_items_body`]).
    ParItems,
}

/// Whether the built-in order of `t`, a type held as one integer, is that of
/// signed ones; `None` for a type held in another way.
pub(super) fn int_order(t: &ValTy) -> Option<bool> {
    match t {
        ValTy::Int(i) => Some(super::signed(*i)),
        ValTy::Char => Some(false),
        // Nanoseconds in an `Int`.
        ValTy::Instant | ValTy::Duration => Some(true),
        _ => None,
    }
}

impl Module<'_> {
    /// The name `@h<k>` of helper `kind` for type `t`, queued on first use.
    pub(super) fn helper(&mut self, kind: Helper, t: &ValTy) -> String {
        let key = (kind, t.clone());
        let k = match self.helpers.iter().position(|h| *h == key) {
            Some(k) => k,
            None => {
                self.helpers.push(key);
                self.helper_queue.push((self.helpers.len() - 1, self.site));
                self.helpers.len() - 1
            }
        };
        format!("@h{k}")
    }

    /// Whether a value of type `t` holds a counted buffer outside a box.
    pub(super) fn counted(&self, t: &ValTy) -> bool {
        let mut seen: Vec<ValTy> = Vec::new();
        let mut todo = vec![t.clone()];
        while let Some(t) = todo.pop() {
            match &t {
                ValTy::List(_)
                | ValTy::Map(..)
                | ValTy::Set(_)
                | ValTy::TreeMap(..)
                | ValTy::TreeSet(_)
                | ValTy::Heap(_)
                | ValTy::Seq(_)
                | ValTy::Fn(..)
                | ValTy::Str
                | ValTy::Bytes
                | ValTy::Sender(_)
                | ValTy::Receiver(_)
                | ValTy::Locked(_)
                | ValTy::Reader
                | ValTy::Writer
                | ValTy::Memory
                | ValTy::Listener
                | ValTy::Conn
                | ValTy::Task(_) => {
                    return true;
                }
                ValTy::Tuple(ts) | ValTy::Union(ts) => todo.extend(ts.iter().cloned()),
                ValTy::Named { ty, .. } => {
                    if seen.contains(&t) || seen.len() > super::MAX_DEPTH {
                        continue;
                    }
                    seen.push(t.clone());
                    let Some(info) = self.prog.types.get(*ty as usize) else {
                        continue;
                    };
                    for v in 0..info.field_tys.len() {
                        let Ok(fs) = self.fields(&t, Some(v)) else {
                            continue;
                        };
                        for f in fs {
                            if self.boxed(*ty, &f) {
                                return true;
                            }
                            todo.push(f);
                        }
                    }
                }
                _ => {}
            }
        }
        false
    }

    /// Whether releasing a value of type `t` can be seen by the program:
    /// it is or holds a channel end, a `Locked`, a stream or network
    /// handle, or a function or sequence, which may capture one. Dropping
    /// anything else only frees memory, so a `for` need not release its
    /// elements early (SH-12), nor make a shared list its own for that.
    pub(super) fn release_observable(&self, t: &ValTy) -> bool {
        let mut seen: Vec<ValTy> = Vec::new();
        let mut todo = vec![t.clone()];
        while let Some(t) = todo.pop() {
            match &t {
                ValTy::Fn(..)
                | ValTy::Seq(_)
                | ValTy::Sender(_)
                | ValTy::Receiver(_)
                | ValTy::Locked(_)
                | ValTy::Reader
                | ValTy::Writer
                | ValTy::Memory
                | ValTy::Listener
                | ValTy::Conn => return true,
                ValTy::List(e) | ValTy::Set(e) | ValTy::TreeSet(e) | ValTy::Heap(e) => {
                    todo.push((**e).clone())
                }
                ValTy::Map(k, v) | ValTy::TreeMap(k, v) => {
                    todo.extend([(**k).clone(), (**v).clone()])
                }
                ValTy::Tuple(ts) | ValTy::Union(ts) => todo.extend(ts.iter().cloned()),
                ValTy::Named { ty, .. } => {
                    if seen.contains(&t) || seen.len() > super::MAX_DEPTH {
                        continue;
                    }
                    seen.push(t.clone());
                    let Some(info) = self.prog.types.get(*ty as usize) else {
                        continue;
                    };
                    for v in 0..info.field_tys.len() {
                        if let Ok(fs) = self.fields(&t, Some(v)) {
                            todo.extend(fs);
                        }
                    }
                }
                _ => {}
            }
        }
        false
    }
}

impl Fn<'_, '_> {
    /// Adds an owner to the buffer at pointer `p` (its count word).
    /// Null-safe; a static object is skipped, a freed one is a count error.
    pub(super) fn inc(&mut self, p: &str) {
        self.line(&format!("call void @agl_rt_retain(ptr {p})"));
    }

    /// Retains value `v`: an owning position took a value it did not
    /// allocate (BK-15).
    pub(super) fn retain(&mut self, v: &V) -> R<()> {
        match &v.ty {
            ValTy::List(_)
            | ValTy::Map(..)
            | ValTy::Set(_)
            | ValTy::TreeMap(..)
            | ValTy::TreeSet(_)
            | ValTy::Heap(_)
            | ValTy::Sender(_)
            | ValTy::Receiver(_)
            | ValTy::Locked(_)
            | ValTy::Reader
            | ValTy::Writer
            | ValTy::Memory
            | ValTy::Listener
            | ValTy::Conn => {
                let p = v.op.clone();
                self.inc(&p);
            }
            ValTy::Str | ValTy::Bytes => {
                let b = self.t();
                self.line(&format!("{b} = extractvalue %str {}, 0", v.op));
                self.line(&format!("call void @agl_rt_str_retain(ptr {b})"));
            }
            t if self.m.counted(t) => {
                let t = t.clone();
                let p = self.spill(v)?;
                self.retain_at(&p, &t)?;
            }
            _ => {}
        }
        Ok(())
    }

    /// The retain helper of `t` as a call operand, `null` when a value of
    /// `t` holds no count.
    pub(super) fn retain_fn(&mut self, t: &ValTy) -> String {
        if self.m.counted(t) {
            self.m.helper(Helper::Retain, t)
        } else {
            "null".into()
        }
    }

    /// The release helper of `t` as a call operand, `null` when a value
    /// of `t` holds no count.
    pub(super) fn release_fn(&mut self, t: &ValTy) -> String {
        if self.m.counted(t) {
            self.m.helper(Helper::Release, t)
        } else {
            "null".into()
        }
    }

    /// What the runtime needs to copy a list of `e` that others share, as two
    /// call operands: the retain helper of an element, and the list's drop
    /// function, as the copy may let go of the original's last owner.
    pub(super) fn copy_fns(&mut self, e: &ValTy) -> String {
        let r = self.retain_fn(e);
        let d = self.drop_fn(&ValTy::List(Box::new(e.clone())));
        format!("ptr {r}, ptr {d}")
    }

    /// Retains the value of type `t` at pointer `p`.
    pub(super) fn retain_at(&mut self, p: &str, t: &ValTy) -> R<()> {
        if !self.m.counted(t) {
            return Ok(());
        }
        match t {
            ValTy::List(_)
            | ValTy::Map(..)
            | ValTy::Set(_)
            | ValTy::TreeMap(..)
            | ValTy::TreeSet(_)
            | ValTy::Heap(_)
            | ValTy::Sender(_)
            | ValTy::Receiver(_)
            | ValTy::Locked(_)
            | ValTy::Reader
            | ValTy::Writer
            | ValTy::Memory
            | ValTy::Listener
            | ValTy::Conn => {
                let b = self.t();
                self.line(&format!("{b} = load ptr, ptr {p}"));
                self.inc(&b);
            }
            // A `%str`'s first word points at its buffer's bytes.
            ValTy::Str | ValTy::Bytes => {
                let b = self.t();
                self.line(&format!("{b} = load ptr, ptr {p}"));
                self.line(&format!("call void @agl_rt_str_retain(ptr {b})"));
            }
            // Its record counts its handles, not at its start.
            ValTy::Task(_) => {
                let b = self.t();
                self.line(&format!("{b} = load ptr, ptr {p}"));
                self.line(&format!("call void @agl_rt_task_retain(ptr {b})"));
            }
            ValTy::Fn(..) | ValTy::Seq(_) => {
                let env = self.t();
                self.line(&format!(
                    "{env} = getelementptr {FN_LTY}, ptr {p}, i32 0, i32 1"
                ));
                let e = self.t();
                self.line(&format!("{e} = load ptr, ptr {env}"));
                let null = self.t();
                self.line(&format!("{null} = icmp eq ptr {e}, null"));
                let (yes, done) = (self.label("env"), self.label("envdone"));
                self.line(&format!("br i1 {null}, label %{done}, label %{yes}"));
                self.start(&yes);
                self.inc(&e);
                self.br(&done);
                self.start(&done);
            }
            _ => {
                let h = self.m.helper(Helper::Retain, t);
                self.line(&format!("call void {h}(ptr {p})"));
            }
        }
        Ok(())
    }
}

impl Fn<'_, '_> {
    /// Releases value `v`: its owner went (design 714).
    pub(super) fn release(&mut self, v: &V) -> R<()> {
        if !self.m.counted(&v.ty) {
            return Ok(());
        }
        if matches!(v.ty, ValTy::Str | ValTy::Bytes) {
            let b = self.t();
            self.line(&format!("{b} = extractvalue %str {}, 0", v.op));
            self.line(&format!("call void @agl_rt_str_release(ptr {b})"));
            return Ok(());
        }
        let t = v.ty.clone();
        let p = self.spill(v)?;
        self.release_at(&p, &t)
    }

    /// Releases the value of type `t` at pointer `p`.
    pub(super) fn release_at(&mut self, p: &str, t: &ValTy) -> R<()> {
        if !self.m.counted(t) {
            return Ok(());
        }
        match t {
            ValTy::List(_)
            | ValTy::Map(..)
            | ValTy::Set(_)
            | ValTy::TreeMap(..)
            | ValTy::TreeSet(_)
            | ValTy::Heap(_) => {
                let b = self.t();
                self.line(&format!("{b} = load ptr, ptr {p}"));
                let d = self.drop_fn(t);
                self.line(&format!("call void @agl_rt_release(ptr {b}, ptr {d})"));
            }
            // A channel end and a cell drop through the runtime (`chan.rs`).
            ValTy::Sender(_)
            | ValTy::Receiver(_)
            | ValTy::Locked(_)
            | ValTy::Reader
            | ValTy::Writer
            | ValTy::Memory
            | ValTy::Listener
            | ValTy::Conn => {
                let b = self.t();
                self.line(&format!("{b} = load ptr, ptr {p}"));
                let d = match t {
                    ValTy::Locked(_) => "@agl_rt_cell_drop".to_string(),
                    ValTy::Reader => "@agl_rt_reader_drop".to_string(),
                    ValTy::Writer => "@agl_rt_writer_drop".to_string(),
                    ValTy::Memory => "@agl_rt_memory_drop".to_string(),
                    ValTy::Listener => self.net_sym("listener_drop"),
                    ValTy::Conn => self.net_sym("conn_drop"),
                    _ => "@agl_rt_end_drop".to_string(),
                };
                self.line(&format!("call void @agl_rt_release(ptr {b}, ptr {d})"));
            }
            ValTy::Str | ValTy::Bytes => {
                let b = self.t();
                self.line(&format!("{b} = load ptr, ptr {p}"));
                self.line(&format!("call void @agl_rt_str_release(ptr {b})"));
            }
            ValTy::Task(_) => {
                let b = self.t();
                self.line(&format!("{b} = load ptr, ptr {p}"));
                self.line(&format!("call void @agl_rt_task_release(ptr {b})"));
            }
            ValTy::Fn(..) | ValTy::Seq(_) => {
                let env = self.t();
                self.line(&format!(
                    "{env} = getelementptr {FN_LTY}, ptr {p}, i32 0, i32 1"
                ));
                let e = self.t();
                self.line(&format!("{e} = load ptr, ptr {env}"));
                // A closure's environment, a `Seq`'s and a cursor each
                // hold their drop function after the count.
                self.line(&format!("call void @agl_rt_release_env(ptr {e})"));
            }
            _ => {
                let h = self.m.helper(Helper::Release, t);
                self.line(&format!("call void {h}(ptr {p})"));
            }
        }
        Ok(())
    }

    /// The drop function of buffer type `t` as a call operand: `null` for
    /// a list, `Map` or `Set` whose elements hold no count.
    fn drop_fn(&mut self, t: &ValTy) -> String {
        match t {
            ValTy::List(e) if !self.m.counted(e) => "null".into(),
            _ if table::parts(t).is_some_and(|(e, ..)| !self.m.counted(&e)) => "null".into(),
            _ => self.m.helper(Helper::Drop, t),
        }
    }

    /// As [`Fn::copy_fns`], for a box whose payload is of type `t`.
    pub(super) fn box_copy_fns(&mut self, t: &ValTy) -> String {
        let r = self.retain_fn(t);
        let d = self.box_drop_fn(t);
        format!("ptr {r}, ptr {d}")
    }

    /// The drop function of a box whose payload is of type `t`, as
    /// [`Fn::drop_fn`] gives one.
    fn box_drop_fn(&mut self, t: &ValTy) -> String {
        if self.m.counted(t) {
            self.m.helper(Helper::BoxDrop, t)
        } else {
            "null".into()
        }
    }

    /// The body of `Drop` for buffer type `t` at `%p`.
    fn drop_body(&mut self, t: &ValTy) -> R<()> {
        match t {
            ValTy::List(e) => {
                let e = (**e).clone();
                let el = self.lty(&e)?;
                let lp = self.t();
                self.line(&format!("{lp} = getelementptr i8, ptr %p, i64 8"));
                let n = self.t();
                self.line(&format!("{n} = load i64, ptr {lp}"));
                let base = self.t();
                self.line(&format!("{base} = getelementptr i8, ptr %p, i64 24"));
                let k = self.alloca("i64");
                self.line(&format!("store i64 0, ptr {k}"));
                let (head, body, end) = (self.label("dh"), self.label("db"), self.label("de"));
                self.br(&head);
                self.start(&head);
                let i = self.t();
                self.line(&format!("{i} = load i64, ptr {k}"));
                let more = self.t();
                self.line(&format!("{more} = icmp slt i64 {i}, {n}"));
                self.line(&format!("br i1 {more}, label %{body}, label %{end}"));
                self.start(&body);
                let x = self.t();
                self.line(&format!("{x} = getelementptr {el}, ptr {base}, i64 {i}"));
                self.release_at(&x, &e)?;
                let nx = self.t();
                self.line(&format!("{nx} = add i64 {i}, 1"));
                self.line(&format!("store i64 {nx}, ptr {k}"));
                self.br(&head);
                self.start(&end);
            }
            _ if table::parts(t).is_some() => self.table_drop(t)?,
            // The two have one header, its root at byte 8.
            _ if tree::parts(t).is_some() || matches!(t, ValTy::Heap(_)) => {
                let rp = self.t();
                self.line(&format!("{rp} = getelementptr i8, ptr %p, i64 8"));
                let root = self.t();
                self.line(&format!("{root} = load ptr, ptr {rp}"));
                let nd = self.m.helper(Helper::NodeDrop, t);
                self.line(&format!("call void @agl_rt_release(ptr {root}, ptr {nd})"));
            }
            _ => return no("a drop of a value that is no buffer", None),
        }
        Ok(())
    }

    /// The body of `NodeDrop` for tree type `t`: the node at `%p` is
    /// `{ count, left, right, height, size, entry }`, as `agl-rt`'s
    /// `tree.rs` lays it out. Of a `Heap`'s node only the runtime knows the
    /// shape.
    fn node_drop_body(&mut self, t: &ValTy, k: usize) -> R<()> {
        if let ValTy::Heap(e) = t {
            return self.heap_node_drop(e, k);
        }
        let Some((e, ..)) = tree::parts(t) else {
            return no("a node drop of a value that is no tree", None);
        };
        let ep = self.t();
        self.line(&format!(
            "{ep} = getelementptr i8, ptr %p, i64 {NODE_ENTRY}"
        ));
        self.release_at(&ep, &e)?;
        for off in [8, 16] {
            let cp = self.t();
            self.line(&format!("{cp} = getelementptr i8, ptr %p, i64 {off}"));
            let c = self.t();
            self.line(&format!("{c} = load ptr, ptr {cp}"));
            self.line(&format!("call void @agl_rt_release(ptr {c}, ptr @h{k})"));
        }
        Ok(())
    }
}

/// The declaration of a named type, whose fields may be boxed.
fn decl_of(t: &ValTy) -> Option<agl_ir::TypeId> {
    match t {
        ValTy::Named { ty, .. } => Some(*ty),
        _ => None,
    }
}

impl Fn<'_, '_> {
    /// The payload pointer of the box whose pointer is stored at `fp`: a
    /// box is `{ i64 count, payload }`.
    pub(super) fn unbox(&mut self, fp: &str) -> String {
        let b = self.t();
        self.line(&format!("{b} = load ptr, ptr {fp}"));
        let pay = self.t();
        self.line(&format!("{pay} = getelementptr i8, ptr {b}, i64 8"));
        pay
    }
}

/// Whether [`Fn::eq_at`] and [`Fn::hash_at`] take a `t` in line, so that its
/// helper, which a table calls through a pointer, is theirs.
fn inline(t: &ValTy) -> bool {
    matches!(
        t,
        ValTy::Unit
            | ValTy::Never
            | ValTy::Int(_)
            | ValTy::Bool
            | ValTy::Char
            | ValTy::Instant
            | ValTy::Duration
            | ValTy::Seeded
            | ValTy::Float(_)
            | ValTy::Str
            | ValTy::Bytes
    )
}

/// Whether `t` is itself a counted buffer or a function value, retained
/// without looking at fields.
fn direct(t: &ValTy) -> bool {
    matches!(
        t,
        ValTy::List(_)
            | ValTy::Map(..)
            | ValTy::Set(_)
            | ValTy::TreeMap(..)
            | ValTy::TreeSet(_)
            | ValTy::Heap(_)
            | ValTy::Seq(_)
            | ValTy::Fn(..)
            | ValTy::Str
            | ValTy::Bytes
            | ValTy::Sender(_)
            | ValTy::Receiver(_)
            | ValTy::Locked(_)
            | ValTy::Reader
            | ValTy::Writer
            | ValTy::Memory
            | ValTy::Listener
            | ValTy::Conn
            | ValTy::Task(_)
    )
}

impl Fn<'_, '_> {
    /// The pointers to the fields of the value of type `t` at `p`, each
    /// with its type, for each variant (one for a record or tuple), after
    /// following a box when `follow` (else a boxed field's pointer is to
    /// the box pointer); and where the variant's tag is, for a sum.
    pub(super) fn parts(&mut self, p: &str, t: &ValTy, follow: bool) -> R<Parts> {
        let l = self.lty(t)?;
        match t {
            ValTy::Tuple(ts) => {
                let mut out = Vec::new();
                for (i, ft) in ts.iter().enumerate() {
                    let fp = self.t();
                    self.line(&format!(
                        "{fp} = getelementptr {l}, ptr {p}, i32 0, i32 {i}"
                    ));
                    out.push((fp, ft.clone()));
                }
                Ok((None, vec![out]))
            }
            ValTy::Union(ms) => {
                let pay = self.t();
                self.line(&format!("{pay} = getelementptr {l}, ptr {p}, i32 0, i32 1"));
                let vs = ms.iter().map(|m| vec![(pay.clone(), m.clone())]).collect();
                Ok((Some(p.to_string()), vs))
            }
            ValTy::Named { ty: decl, .. } => {
                let decl = *decl;
                let info = self.m.type_info(decl)?;
                let (sum, n) = match &info.shape {
                    Shape::Sum(vs) => (true, vs.len()),
                    _ if record_names(info).is_some() => (false, 1),
                    _ => return no(format!("a value of type `{}`", info.name), None),
                };
                let mut out = Vec::new();
                for v in 0..n {
                    let fs = self.m.fields(t, sum.then_some(v))?;
                    let (sl, base) = if sum {
                        let pay = self.t();
                        self.line(&format!("{pay} = getelementptr {l}, ptr {p}, i32 0, i32 1"));
                        (self.m.strukt(&fs, Some(decl), 0)?.0, pay)
                    } else {
                        (l.clone(), p.to_string())
                    };
                    let mut fps = Vec::new();
                    for (i, ft) in fs.iter().enumerate() {
                        let fp = self.t();
                        self.line(&format!(
                            "{fp} = getelementptr {sl}, ptr {base}, i32 0, i32 {i}"
                        ));
                        let at = if follow && self.m.boxed(decl, ft) {
                            self.unbox(&fp)
                        } else {
                            fp
                        };
                        fps.push((at, ft.clone()));
                    }
                    out.push(fps);
                }
                Ok((sum.then(|| p.to_string()), out))
            }
            other => no(format!("a value of type `{}`", self.m.show_ty(other)), None),
        }
    }

    /// Runs `each` on the fields of the variant the value at `p` holds.
    fn by_variant(
        &mut self,
        p: &str,
        t: &ValTy,
        mut each: impl FnMut(&mut Self, &[(String, ValTy)]) -> R<()>,
    ) -> R<()> {
        let (tag, vs) = self.parts(p, t, false)?;
        let Some(tp) = tag else {
            if let Some(fs) = vs.first() {
                each(self, fs)?;
            }
            return Ok(());
        };
        let tag = self.t();
        self.line(&format!("{tag} = load i32, ptr {tp}"));
        let end = self.label("vend");
        for (i, fs) in vs.iter().enumerate() {
            let (this, next) = (self.label("var"), self.label("vnext"));
            let is = self.t();
            self.line(&format!("{is} = icmp eq i32 {tag}, {i}"));
            self.line(&format!("br i1 {is}, label %{this}, label %{next}"));
            self.start(&this);
            each(self, fs)?;
            self.br(&end);
            self.start(&next);
        }
        self.br(&end);
        self.start(&end);
        Ok(())
    }

    /// `a == b` for values of type `t` at pointers `a` and `b`, as an `i1`.
    pub(super) fn eq_at(&mut self, a: &str, b: &str, t: &ValTy) -> R<String> {
        let t = t.clone();
        let l = self.lty(&t)?;
        let load2 = |me: &mut Self| {
            let (x, y) = (me.t(), me.t());
            me.line(&format!("{x} = load {l}, ptr {a}"));
            me.line(&format!("{y} = load {l}, ptr {b}"));
            (x, y)
        };
        Ok(match &t {
            ValTy::Unit | ValTy::Never => "true".into(),
            ValTy::Int(_)
            | ValTy::Bool
            | ValTy::Char
            | ValTy::Instant
            | ValTy::Duration
            | ValTy::Seeded => {
                let (x, y) = load2(self);
                let r = self.t();
                self.line(&format!("{r} = icmp eq {l} {x}, {y}"));
                r
            }
            ValTy::Float(_) => {
                let (x, y) = load2(self);
                self.float_eq(&l, &x, &y)
            }
            ValTy::Str | ValTy::Bytes => {
                let r = self.t();
                self.line(&format!("{r} = call i1 @agl_rt_str_eq(ptr {a}, ptr {b})"));
                r
            }
            _ => {
                let h = self.m.helper(Helper::Eq, &t);
                let r = self.t();
                self.line(&format!("{r} = call i1 {h}(ptr {a}, ptr {b})"));
                r
            }
        })
    }

    /// `a == b` for values `a` and `b` of one type.
    pub(super) fn eq_values(&mut self, a: &V, b: &V) -> R<String> {
        let (pa, pb) = (self.spill(a)?, self.spill(b)?);
        self.eq_at(&pa, &pb, &a.ty)
    }

    /// The body of eq helper for `t`: `%a`, `%b` to `%r`, an `i1` slot.
    fn eq_body(&mut self, t: &ValTy) -> R<()> {
        self.line("store i1 false, ptr %r");
        let done = self.label("eqdone");
        match t {
            ValTy::List(e) => {
                let (la, lb) = (self.t(), self.t());
                self.line(&format!("{la} = load ptr, ptr %a"));
                self.line(&format!("{lb} = load ptr, ptr %b"));
                let (na, nb) = (self.list_len(&la), self.list_len(&lb));
                let same = self.t();
                self.line(&format!("{same} = icmp eq i64 {na}, {nb}"));
                let go = self.label("eqitems");
                self.line(&format!("br i1 {same}, label %{go}, label %{done}"));
                self.start(&go);
                let e = (**e).clone();
                let lb2 = lb.clone();
                self.each(&la, &e, None, |me, _, i, _| {
                    let pa = me.elem_ptr_of(&la, &e, i)?;
                    let pb = me.elem_ptr_of(&lb2, &e, i)?;
                    let q = me.eq_at(&pa, &pb, &e)?;
                    let more = me.label("eqmore");
                    me.line(&format!("br i1 {q}, label %{more}, label %{done}"));
                    me.start(&more);
                    Ok(())
                })?;
                self.line("store i1 true, ptr %r");
                self.br(&done);
            }
            _ if inline(t) => {
                let q = self.eq_at("%a", "%b", t)?;
                self.line(&format!("store i1 {q}, ptr %r"));
                self.br(&done);
            }
            _ if table::parts(t).is_some() => {
                let q = self.table_eq(t)?;
                self.line(&format!("store i1 {q}, ptr %r"));
                self.br(&done);
            }
            ValTy::Heap(e) => {
                let q = self.heap_eq(e)?;
                self.line(&format!("store i1 {q}, ptr %r"));
                self.br(&done);
            }
            // Entries compared in key order.
            _ if let Some((e, ..)) = tree::parts(t) => {
                let h = self.eq_fn(&e);
                let (ta, tb) = (self.t(), self.t());
                self.line(&format!("{ta} = load ptr, ptr %a"));
                self.line(&format!("{tb} = load ptr, ptr %b"));
                let q = self.t();
                self.line(&format!(
                    "{q} = call i1 @agl_rt_tree_eq(ptr {ta}, ptr {tb}, ptr {h})"
                ));
                self.line(&format!("store i1 {q}, ptr %r"));
                self.br(&done);
            }
            _ if let Some(ts) = self.m.deque(t) => self.deque_eq(t, &ts, &done)?,
            _ if let Some(ts) = self.m.lru(t) => self.lru_eq(t, &ts, &done)?,
            _ => {
                let (tag_a, va) = self.parts("%a", t, true)?;
                let (tag_b, vb) = self.parts("%b", t, true)?;
                if let (Some(ta), Some(tb)) = (tag_a, tag_b) {
                    let (x, y) = (self.t(), self.t());
                    self.line(&format!("{x} = load i32, ptr {ta}"));
                    self.line(&format!("{y} = load i32, ptr {tb}"));
                    let same = self.t();
                    self.line(&format!("{same} = icmp eq i32 {x}, {y}"));
                    for (i, (fa, fb)) in va.iter().zip(&vb).enumerate() {
                        let (this, next) = (self.label("eqv"), self.label("eqnext"));
                        let is = self.t();
                        self.line(&format!("{is} = icmp eq i32 {x}, {i}"));
                        let both = self.t();
                        self.line(&format!("{both} = and i1 {is}, {same}"));
                        self.line(&format!("br i1 {both}, label %{this}, label %{next}"));
                        self.start(&this);
                        self.eq_fields(fa, fb, &done)?;
                        self.start(&next);
                    }
                    self.br(&done);
                } else if let (Some(fa), Some(fb)) = (va.first(), vb.first()) {
                    self.eq_fields(fa, fb, &done)?;
                } else {
                    self.br(&done);
                }
            }
        }
        self.start(&done);
        Ok(())
    }

    /// Compares field by field; all equal stores true in `%r`. Ends the
    /// block, branching to `done`.
    fn eq_fields(&mut self, fa: &[(String, ValTy)], fb: &[(String, ValTy)], done: &str) -> R<()> {
        for ((pa, t), (pb, _)) in fa.iter().zip(fb) {
            let q = self.eq_at(pa, pb, t)?;
            let more = self.label("eqf");
            self.line(&format!("br i1 {q}, label %{more}, label %{done}"));
            self.start(&more);
        }
        self.line("store i1 true, ptr %r");
        self.br(done);
        Ok(())
    }

    /// The hash of the value of type `t` at `a` under `seed`, both `i64`s:
    /// one for two values [`Fn::eq_at`] calls equal. It is `agl-interp`'s
    /// `value::hash`, word for word.
    pub(super) fn hash_at(&mut self, a: &str, t: &ValTy, seed: &str) -> R<String> {
        let l = self.lty(t)?;
        Ok(match t {
            ValTy::Unit | ValTy::Never => "0".into(),
            ValTy::Int(i) => {
                let x = self.load(t.clone(), a)?;
                self.widen64(&x, *i)?
            }
            ValTy::Instant | ValTy::Duration | ValTy::Seeded => self.load(t.clone(), a)?.op,
            ValTy::Bool | ValTy::Char => {
                let x = self.load(t.clone(), a)?;
                let r = self.t();
                self.line(&format!("{r} = zext {l} {} to i64", x.op));
                r
            }
            ValTy::Float(f) => {
                let x = self.load(t.clone(), a)?;
                let mut one = self.float_one(&l, &x.op);
                if *f == agl_ir::FloatTy::Float32 {
                    let d = self.t();
                    self.line(&format!("{d} = fpext float {one} to double"));
                    one = d;
                }
                let bits = self.t();
                self.line(&format!("{bits} = bitcast double {one} to i64"));
                bits
            }
            ValTy::Str | ValTy::Bytes => {
                let r = self.t();
                self.line(&format!(
                    "{r} = call i64 @agl_rt_str_hash(ptr {a}, i64 {seed})"
                ));
                r
            }
            _ => {
                let h = self.m.helper(Helper::Hash, t);
                let r = self.t();
                self.line(&format!("{r} = call i64 {h}(ptr {a}, i64 {seed})"));
                r
            }
        })
    }

    /// Adds the `i64` `x` to the hash in `%r`, as `agl-rt`'s `hash::mix`:
    /// the halves of a 128-bit product, xored.
    pub(super) fn mix(&mut self, x: &str) {
        let [h, a, w, m, lo, top, hi, r] = std::array::from_fn(|_| self.t());
        self.line(&format!("{h} = load i64, ptr %r"));
        self.line(&format!("{a} = xor i64 {h}, {x}"));
        self.line(&format!("{w} = zext i64 {a} to i128"));
        self.line(&format!("{m} = mul i128 {w}, 11400714819323198485"));
        self.line(&format!("{lo} = trunc i128 {m} to i64"));
        self.line(&format!("{top} = lshr i128 {m}, 64"));
        self.line(&format!("{hi} = trunc i128 {top} to i64"));
        self.line(&format!("{r} = xor i64 {lo}, {hi}"));
        self.line(&format!("store i64 {r}, ptr %r"));
    }

    /// Adds the hash of the value of type `t` at `a` to the one in `%r`, in
    /// the body of a hash helper.
    pub(super) fn mix_at(&mut self, a: &str, t: &ValTy) -> R<()> {
        let x = self.hash_at(a, t, "%s")?;
        self.mix(&x);
        Ok(())
    }

    /// The body of hash helper for `t`: `%a` under `%s` to `%r`, an `i64`
    /// slot, as design 962 words it. Each arm reads what its arm in
    /// [`Fn::eq_body`] compares, and what that refuses to build it refuses
    /// in the same words.
    fn hash_body(&mut self, t: &ValTy) -> R<()> {
        self.line("store i64 %s, ptr %r");
        if let ValTy::Named { ty, .. } = t {
            self.mix(&ty.to_string());
        }
        match t {
            ValTy::List(e) => {
                let l = self.t();
                self.line(&format!("{l} = load ptr, ptr %a"));
                let n = self.list_len(&l);
                self.mix(&n);
                let e = (**e).clone();
                self.each(&l, &e, None, |me, _, i, _| {
                    let p = me.elem_ptr_of(&l, &e, i)?;
                    me.mix_at(&p, &e)
                })?;
            }
            _ if inline(t) => {
                let x = self.hash_at("%a", t, "%s")?;
                self.line(&format!("store i64 {x}, ptr %r"));
            }
            _ if table::parts(t).is_some() => {
                let x = self.table_hash(t)?;
                self.line(&format!("store i64 {x}, ptr %r"));
            }
            // A record of a tree has its tree's place, and so has a `Heap`.
            _ if let Some(tree) = self.m.sorted(t) => self.tree_hash(&tree)?,
            _ if let Some(e) = self.m.heap(t) => self.heap_hash(&e)?,
            _ if let Some(ts) = self.m.deque(t) => self.deque_hash(t, &ts)?,
            _ if let Some(ts) = self.m.lru(t) => self.lru_hash(t, &ts)?,
            _ => {
                let (tag, vs) = self.parts("%a", t, true)?;
                let Some(tp) = tag else {
                    for (p, ft) in vs.first().into_iter().flatten() {
                        self.mix_at(p, ft)?;
                    }
                    return Ok(());
                };
                let tag = self.t();
                self.line(&format!("{tag} = load i32, ptr {tp}"));
                // A union's member says what it is: the tag is no part.
                let union = matches!(t, ValTy::Union(_));
                if !union {
                    let word = self.t();
                    self.line(&format!("{word} = zext i32 {tag} to i64"));
                    self.mix(&word);
                }
                let done = self.label("hashdone");
                for (i, fs) in vs.iter().enumerate() {
                    let (this, next) = (self.label("hashv"), self.label("hashnext"));
                    let is = self.t();
                    self.line(&format!("{is} = icmp eq i32 {tag}, {i}"));
                    self.line(&format!("br i1 {is}, label %{this}, label %{next}"));
                    self.start(&this);
                    for (p, ft) in fs {
                        if union {
                            let x = self.hash_at(p, ft, "%s")?;
                            self.line(&format!("store i64 {x}, ptr %r"));
                        } else {
                            self.mix_at(p, ft)?;
                        }
                    }
                    self.br(&done);
                    self.start(&next);
                }
                self.br(&done);
                self.start(&done);
            }
        }
        Ok(())
    }

    /// Adds the tree of type `t` at `%a` to the hash in `%r`: its length,
    /// then each entry's parts in key order.
    fn tree_hash(&mut self, t: &ValTy) -> R<()> {
        let Some((e, key, value)) = tree::parts(t) else {
            return no("the hash of a value that is no tree", None);
        };
        let voff = self.voff(&e, value.is_some())?;
        let k = self.hash_fn(&key);
        let v = match &value {
            Some(v) => self.hash_fn(v),
            None => "null".into(),
        };
        let (h, acc, x) = (self.t(), self.t(), self.t());
        self.line(&format!("{h} = load ptr, ptr %a"));
        self.line(&format!("{acc} = load i64, ptr %r"));
        self.line(&format!(
            "{x} = call i64 @agl_rt_tree_hash(ptr {h}, i64 {acc}, i64 %s, ptr {k}, ptr {v}, i64 {voff})"
        ));
        self.line(&format!("store i64 {x}, ptr %r"));
        Ok(())
    }

    /// The body of a cmp helper for `t` ordered by `ord`: `%a`, `%b` to
    /// `%r`, an `i32` slot.
    fn cmp_body(&mut self, t: &ValTy, ord: OrdBy) -> R<()> {
        let l = self.lty(t)?;
        if let OrdBy::Func(f) = ord {
            let callee = self.m.func(f)?;
            let contracted = callee.contract.is_some();
            let rt = callee.types.as_ref().map(|ts| ts.ret.clone());
            let Some(rt) = rt else {
                return no(
                    format!("`{}`, which lowering does not type", callee.name),
                    None,
                );
            };
            let rl = self.lty(&rt)?;
            let (x, y) = (self.t(), self.t());
            self.line(&format!("{x} = load {l}, ptr %a"));
            self.line(&format!("{y} = load {l}, ptr %b"));
            let site = self.t();
            self.line(&format!("{site} = ptrtoint ptr %ctx to i32"));
            let extra = if contracted {
                format!(", i32 {site}, i64 0")
            } else {
                String::new()
            };
            // The runtime calls this thunk, and no trap unwinds through
            // the runtime: a trap is caught here, noted as pending and
            // answered `Equal`; the runtime returns and its compiled caller
            // raises it again (design 712).
            let (depth, deep) = self.open_frame(&site);
            let (go, ok) = (self.label("go"), self.label("ok"));
            let (caught, failed, done) = (
                self.label("caught"),
                self.label("failed"),
                self.label("done"),
            );
            self.line(&format!("br i1 {deep}, label %{failed}, label %{go}"));
            self.start(&go);
            let o = self.t();
            self.line(&format!(
                "{o} = invoke {rl} @f{f}({l} {x}, {l} {y}{extra}) to label %{ok} unwind label %{caught}"
            ));
            self.start(&ok);
            self.pop(&depth);
            // `Less`, `Equal`, `Greater` are variants 0, 1 and 2.
            let tag = self.t();
            self.line(&format!("{tag} = extractvalue {rl} {o}, 0"));
            let r = self.t();
            self.line(&format!("{r} = sub i32 {tag}, 1"));
            self.line(&format!("store i32 {r}, ptr %r"));
            self.br(&done);
            self.start(&caught);
            let lp = self.t();
            self.line(&format!("{lp} = landingpad {{ ptr, i32 }} catch ptr null"));
            self.br(&failed);
            self.start(&failed);
            self.line("call void @agl_rt_set_pending()");
            self.line("store i32 0, ptr %r");
            self.br(&done);
            self.start(&done);
            self.eh = true;
            return Ok(());
        }
        let (lt, gt) = match t {
            _ if let Some(signed) = int_order(t) => {
                let (x, y) = (self.t(), self.t());
                self.line(&format!("{x} = load {l}, ptr %a"));
                self.line(&format!("{y} = load {l}, ptr %b"));
                let s = if signed { "s" } else { "u" };
                let (lt, gt) = (self.t(), self.t());
                self.line(&format!("{lt} = icmp {s}lt {l} {x}, {y}"));
                self.line(&format!("{gt} = icmp {s}gt {l} {x}, {y}"));
                (lt, gt)
            }
            ValTy::Float(_) => {
                let (x, y) = (self.t(), self.t());
                self.line(&format!("{x} = load {l}, ptr %a"));
                self.line(&format!("{y} = load {l}, ptr %b"));
                let lt = self.float_lt(&l, &x, &y);
                let gt = self.float_lt(&l, &y, &x);
                (lt, gt)
            }
            ValTy::Str | ValTy::Bytes => {
                let c = self.t();
                self.line(&format!("{c} = call i32 @agl_rt_str_cmp(ptr %a, ptr %b)"));
                self.line(&format!("store i32 {c}, ptr %r"));
                return Ok(());
            }
            other => return no(format!("an order of `{}`", self.m.show_ty(other)), None),
        };
        let a = self.t();
        self.line(&format!("{a} = select i1 {gt}, i32 1, i32 0"));
        let r = self.t();
        self.line(&format!("{r} = select i1 {lt}, i32 -1, i32 {a}"));
        self.line(&format!("store i32 {r}, ptr %r"));
        Ok(())
    }

    /// Helper `k`'s definition.
    pub(super) fn helper_def(m: &mut Module<'_>, k: usize) -> R<String> {
        let Some((kind, t)) = m.helpers.get(k).cloned() else {
            return no("a helper that does not exist", None);
        };
        if has_param(&t) {
            return no("a helper of a generic type", None);
        }
        let anchor = m.anchor;
        let f = m.func(anchor)?;
        let mut me = Fn::blank(m, anchor, f, Vec::new(), ValTy::Unit);
        let maker_sig;
        let value_rl;
        let (sig, slot, ret) = match kind {
            Helper::Retain if direct(&t) => {
                me.retain_at("%p", &t)?;
                ("void @h{k}(ptr %p)", None, "ret void".to_string())
            }
            Helper::Retain => {
                let decl = decl_of(&t);
                me.by_variant("%p", &t, |me, fs| {
                    for (p, ft) in fs {
                        if decl.is_some_and(|d| me.m.boxed(d, ft)) {
                            let b = me.t();
                            me.line(&format!("{b} = load ptr, ptr {p}"));
                            me.inc(&b);
                        } else {
                            me.retain_at(p, ft)?;
                        }
                    }
                    Ok(())
                })?;
                ("void @h{k}(ptr %p)", None, "ret void".to_string())
            }
            Helper::Release if direct(&t) => {
                me.release_at("%p", &t)?;
                ("void @h{k}(ptr %p)", None, "ret void".to_string())
            }
            Helper::Release => {
                let decl = decl_of(&t);
                me.by_variant("%p", &t, |me, fs| {
                    for (p, ft) in fs {
                        if decl.is_some_and(|d| me.m.boxed(d, ft)) {
                            let b = me.t();
                            me.line(&format!("{b} = load ptr, ptr {p}"));
                            let d = me.box_drop_fn(ft);
                            me.line(&format!("call void @agl_rt_release(ptr {b}, ptr {d})"));
                        } else {
                            me.release_at(p, ft)?;
                        }
                    }
                    Ok(())
                })?;
                ("void @h{k}(ptr %p)", None, "ret void".to_string())
            }
            Helper::BoxDrop => {
                let pay = me.t();
                me.line(&format!("{pay} = getelementptr i8, ptr %p, i64 8"));
                me.release_at(&pay, &t)?;
                ("void @h{k}(ptr %p)", None, "ret void".to_string())
            }
            Helper::Drop => {
                me.drop_body(&t)?;
                ("void @h{k}(ptr %p)", None, "ret void".to_string())
            }
            Helper::NodeDrop => {
                me.node_drop_body(&t, k)?;
                ("void @h{k}(ptr %p)", None, "ret void".to_string())
            }
            Helper::EnvDrop => {
                let caps = me.t();
                me.line(&format!("{caps} = getelementptr i8, ptr %p, i64 16"));
                me.release_at(&caps, &t)?;
                ("void @h{k}(ptr %p)", None, "ret void".to_string())
            }
            Helper::TakenEnvDrop(mask) => {
                me.taken_env_drop_body(&t, mask)?;
                ("void @h{k}(ptr %p)", None, "ret void".to_string())
            }
            Helper::Eq => {
                me.eq_body(&t)?;
                (SAME_SIG, Some("i1"), String::new())
            }
            Helper::Hash => {
                me.hash_body(&t)?;
                ("i64 @h{k}(ptr %a, i64 %s)", Some("i64"), String::new())
            }
            Helper::SameKey => {
                me.same_key_body(&t)?;
                (SAME_SIG, Some("i1"), String::new())
            }
            Helper::Cmp(ord) => {
                me.cmp_body(&t, ord)?;
                (
                    "i32 @h{k}(ptr %ctx, ptr %a, ptr %b)",
                    Some("i32"),
                    String::new(),
                )
            }
            Helper::Fill(fill) => {
                me.fill_body(&t, fill)?;
                (
                    "i64 @h{k}(ptr %v, ptr %out, i64 %max, ptr %err, i32 %site)",
                    Some("i64"),
                    String::new(),
                )
            }
            Helper::Drain(drain) => {
                me.sink_body(&t, drain, true)?;
                (
                    "i64 @h{k}(ptr %v, ptr %data, ptr %err, i32 %site)",
                    Some("i64"),
                    String::new(),
                )
            }
            Helper::Finish(finish) => {
                me.sink_body(&t, finish, false)?;
                (
                    "i64 @h{k}(ptr %v, ptr %err, i32 %site)",
                    Some("i64"),
                    String::new(),
                )
            }
            Helper::Pump(chunks, fill) => {
                me.pump_body(&t, chunks, fill)?;
                (
                    "i32 @h{k}(ptr %t, ptr %f, ptr %env, ptr %slot)",
                    Some("i32"),
                    String::new(),
                )
            }
            Helper::Maker {
                writer,
                sized,
                stream,
            } => {
                maker_sig = me.maker_body(&t, writer, sized, stream)?;
                (maker_sig.as_str(), Some("ptr"), String::new())
            }
            Helper::JsonEnc(c) => {
                me.json_enc_body(&t, c)?;
                ("void @h{k}(ptr %w, ptr %p)", None, "ret void".to_string())
            }
            Helper::FileError => {
                me.file_error_body(&t)?;
                (
                    "void @h{k}(i32 %v, ptr %s, ptr %out)",
                    None,
                    "ret void".to_string(),
                )
            }
            Helper::JsonDec(_) | Helper::JsonValue => {
                let c = match kind {
                    Helper::JsonDec(c) => Some(c),
                    _ => None,
                };
                me.json_dec_body(&t, c)?;
                (
                    "i1 @h{k}(ptr %doc, i64 %n, ptr %err, ptr %out, i32 %site)",
                    Some("i1"),
                    String::new(),
                )
            }
            Helper::ParRun => (me.par_run_body(&t), None, String::new()),
            Helper::ParItems => (me.par_items_body(&t)?, None, String::new()),
            Helper::StdValue { .. } | Helper::CtorValue { .. } => {
                let (sig, rl) = me.value_body(&t, kind)?;
                maker_sig = sig;
                value_rl = rl;
                (maker_sig.as_str(), Some(value_rl.as_str()), String::new())
            }
        };
        let mut out = String::new();
        let sig = sig.replace("{k}", &k.to_string());
        let _ = writeln!(out, "define private {sig} {} {{\nentry:", me.attrs());
        if let Some(sl) = slot {
            let _ = writeln!(out, "  %r = alloca {sl}");
            me.line(&format!("%rv = load {sl}, ptr %r"));
            me.line(&format!("ret {sl} %rv"));
        } else {
            me.line(&ret);
        }
        out.push_str(&me.allocas);
        out.push_str(&me.body);
        out.push_str("}\n\n");
        Ok(out)
    }
}
