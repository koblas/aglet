//! `std.json` under `agl build` (DOC-SPEC 13, "Time and JSON"; design
//! 803): one encoder per codec and type, a [`Helper::JsonEnc`] `void
//! (ptr w, ptr value)` that `agl-rt`'s `json.rs` writer drives. An
//! encoder writes the scalar parts of the value and pushes the others as
//! pieces, last first, in `agl-interp`'s `encode` order; it never calls
//! another encoder, so any depth encodes in constant native stack (JS-9,
//! BK-71).

use super::float::float_const;
use super::helper::Helper;
use super::{Fn, MAX_DEPTH, Module, R, Site, V, no, text_at};
use agl_ir::pattern::{NfaInst, Pattern};
use agl_ir::{Codec, CodecId, FloatTy, Holds, Loc, Refine, Shape, ValTy};

/// The opcodes of a pattern table, as the table in `agl-rt`'s
/// `pattern.rs` module docs names them (its `OP_*` constants).
const OP_CHAR: i32 = 0;
const OP_ANY: i32 = 1;
const OP_CLASS: i32 = 2;
const OP_SPLIT: i32 = 3;
const OP_JMP: i32 = 4;
const OP_MATCH: i32 = 5;

/// `p`'s compiled NFA as the table `agl-rt`'s `pattern.rs` runs (design
/// 814, BK-86), laid out as that module's docs say: little-endian `i32`
/// words, the instruction count, each instruction as `(op, a, b)`, then
/// each class as `(negated, n, lo0, hi0, …)`; a class instruction's `a`
/// is the word its class starts at.
fn pattern_table(p: &Pattern) -> Vec<u8> {
    let nfa = p.nfa();
    let word = |x: usize| i32::try_from(x).unwrap_or(i32::MAX);
    let mut starts = Vec::with_capacity(nfa.classes.len());
    let mut at = 1 + 3 * nfa.insts.len();
    for c in &nfa.classes {
        starts.push(word(at));
        at += 2 + 2 * c.ranges.len();
    }
    let mut words = vec![word(nfa.insts.len())];
    for i in &nfa.insts {
        words.extend(match *i {
            NfaInst::Char(c) => [OP_CHAR, word(c as usize), 0],
            NfaInst::Any => [OP_ANY, 0, 0],
            NfaInst::Class(k) => [OP_CLASS, starts.get(k as usize).copied().unwrap_or(-1), 0],
            NfaInst::Split(a, b) => [OP_SPLIT, a, b],
            NfaInst::Jmp(a) => [OP_JMP, a, 0],
            NfaInst::Match => [OP_MATCH, 0, 0],
        });
    }
    for c in &nfa.classes {
        words.extend([i32::from(c.negated), word(c.ranges.len())]);
        for &(lo, hi) in &c.ranges {
            words.extend([word(lo as usize), word(hi as usize)]);
        }
    }
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// The item count from which a collection's `string.debug` text is over
/// the 60 bytes a refinement message shows (design 814, BK-85): each
/// item's text is at least 1 byte and items are joined by `", "` inside
/// `[…]`, so `n` items take at least `3n` bytes (`Map.from([…])` and
/// `Set.from([…])` more). 20 items can take exactly 60 and are shown;
/// 21 take at least 63.
pub(super) const UNSHOWN_ITEMS: i64 = 21;

/// `s` as a JSON string, quoted and escaped as `agl-rt` writes one.
fn quoted(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The text before member `name`, the `n`th: `"name":`, after a comma
/// unless it is the first.
fn member_key(name: &str, n: usize) -> String {
    let comma = if n > 0 { "," } else { "" };
    format!("{comma}{}:", quoted(name))
}

/// Raises `need` past every [`ValTy::Param`] in `t`.
fn params_in(t: &ValTy, need: &mut usize) {
    match t {
        ValTy::Param(n) => *need = (*need).max(*n as usize + 1),
        ValTy::List(x) | ValTy::Set(x) | ValTy::Seq(x) => params_in(x, need),
        ValTy::Map(k, v) => {
            params_in(k, need);
            params_in(v, need);
        }
        ValTy::Tuple(ts) | ValTy::Union(ts) | ValTy::Named { args: ts, .. } => {
            for x in ts {
                params_in(x, need);
            }
        }
        _ => {}
    }
}

/// Binds each [`ValTy::Param`] of `template` that `actual` fills in.
fn bind(template: &ValTy, actual: &ValTy, got: &mut [Option<ValTy>]) {
    match (template, actual) {
        (ValTy::Param(n), a) => {
            if let Some(slot @ None) = got.get_mut(*n as usize) {
                *slot = Some(a.clone());
            }
        }
        (ValTy::List(x), ValTy::List(y))
        | (ValTy::Set(x), ValTy::Set(y))
        | (ValTy::Seq(x), ValTy::Seq(y)) => bind(x, y, got),
        (ValTy::Map(k, v), ValTy::Map(k2, v2)) => {
            bind(k, k2, got);
            bind(v, v2, got);
        }
        (ValTy::Tuple(xs), ValTy::Tuple(ys)) | (ValTy::Union(xs), ValTy::Union(ys)) => {
            for (x, y) in xs.iter().zip(ys) {
                bind(x, y, got);
            }
        }
        (ValTy::Named { ty: a, args: xs }, ValTy::Named { ty: b, args: ys }) if a == b => {
            for (x, y) in xs.iter().zip(ys) {
                bind(x, y, got);
            }
        }
        _ => {}
    }
}

impl Module<'_> {
    /// The type codec `c` reads and writes, `None` for one no value has.
    pub(super) fn codec_ty(&self, c: CodecId) -> Option<ValTy> {
        self.codec_ty_at(c, &mut Vec::new())
    }

    /// The type of codec `c`; `open` holds the codecs whose type is being
    /// worked out, which give `None` (a recursive type's own field).
    fn codec_ty_at(&self, c: CodecId, open: &mut Vec<CodecId>) -> Option<ValTy> {
        if open.len() > MAX_DEPTH || open.contains(&c) {
            return None;
        }
        open.push(c);
        let t = self.codec_ty_of(c, open);
        open.pop();
        t
    }

    fn codec_ty_of(&self, c: CodecId, open: &mut Vec<CodecId>) -> Option<ValTy> {
        let mut at = |c: &CodecId| self.codec_ty_at(*c, open);
        // A generic type's arguments, when lowering left them out of the
        // codec (a prelude `Result`), are read off its fields' codecs.
        let named = |ty: &agl_ir::TypeId,
                     targs: &agl_ir::TypeArgs,
                     fields: Vec<&[CodecId]>,
                     at: &mut dyn FnMut(&CodecId) -> Option<ValTy>| {
            let args = self.prog.type_arg_tys.get(*targs as usize)?.clone();
            let info = self.prog.types.get(*ty as usize)?;
            let mut need = 0;
            for f in info.field_tys.iter().flatten() {
                params_in(f, &mut need);
            }
            if args.len() >= need {
                return Some(ValTy::Named { ty: *ty, args });
            }
            let mut got: Vec<Option<ValTy>> = vec![None; need];
            for (tys, cs) in info.field_tys.iter().zip(fields) {
                for (ft, c) in tys.iter().zip(cs) {
                    if let Some(ct) = at(c) {
                        bind(ft, &ct, &mut got);
                    }
                }
            }
            let args = got.into_iter().collect::<Option<Vec<_>>>()?;
            Some(ValTy::Named { ty: *ty, args })
        };
        Some(match self.prog.codecs.get(c as usize)? {
            Codec::Unit => ValTy::Unit,
            Codec::Bool => ValTy::Bool,
            Codec::Int(it) => ValTy::Int(*it),
            Codec::Float(f) => ValTy::Float(*f),
            Codec::Str => ValTy::Str,
            Codec::Bytes => ValTy::Bytes,
            Codec::Instant => ValTy::Instant,
            Codec::Duration => ValTy::Duration,
            Codec::Value => ValTy::Named {
                ty: self.prog.std_type("json.Value")?,
                args: Vec::new(),
            },
            Codec::List(x) => ValTy::List(Box::new(at(x)?)),
            Codec::Set { item, .. } => ValTy::Set(Box::new(at(item)?)),
            Codec::Map { key, value, .. } => ValTy::Map(Box::new(at(key)?), Box::new(at(value)?)),
            Codec::Tuple(cs) => ValTy::Tuple(cs.iter().map(at).collect::<Option<_>>()?),
            Codec::Option { some, .. } => ValTy::Named {
                ty: self.prog.prelude.option,
                args: vec![at(some)?],
            },
            Codec::Record {
                ty, targs, fields, ..
            } => named(ty, targs, vec![fields], &mut at)?,
            Codec::Newtype { ty, targs, inner } => {
                named(ty, targs, vec![std::slice::from_ref(inner)], &mut at)?
            }
            Codec::Sum {
                ty,
                targs,
                variants,
            } => named(
                ty,
                targs,
                variants.iter().map(Vec::as_slice).collect(),
                &mut at,
            )?,
            Codec::Refine { base, .. } => at(base)?,
            Codec::Union(cs) => ValTy::Union(cs.iter().map(at).collect::<Option<_>>()?),
            Codec::Unsupported(_) => return None,
        })
    }
}

impl Fn<'_, '_> {
    /// `json.encode` of `v` by codec `codec`: a new `String`. The value is
    /// only read.
    pub(super) fn json_encode(&mut self, v: &V, codec: Option<CodecId>, loc: Loc) -> R<V> {
        let Some(c) = codec else {
            return no("`json.encode` of a type with no codec", Some(loc));
        };
        let p = self.spill(v)?;
        let enc = self.m.helper(Helper::JsonEnc(c), &v.ty);
        let w = self.t();
        self.line(&format!("{w} = call ptr @agl_rt_jw_new()"));
        self.line(&format!("call void {enc}(ptr {w}, ptr {p})"));
        let out = self.alloca("%str");
        self.line(&format!("call void @agl_rt_jw_run(ptr {w}, ptr {out})"));
        self.load(ValTy::Str, &out)
    }

    /// `json.name` on the evaluated arguments `vals`, its codec `codec`.
    pub(super) fn json_member(
        &mut self,
        name: &str,
        vals: &[V],
        codec: Option<CodecId>,
        loc: Loc,
    ) -> R<V> {
        match (name, vals) {
            ("encode", [v]) => self.json_encode(v, codec, loc),
            ("decode", [text]) => match codec {
                Some(c) => self.json_read(text, Some(c), loc),
                None => no("`json.decode` of a type with no codec", Some(loc)),
            },
            ("parse", [text]) => self.json_read(text, None, loc),
            _ => no(format!("`json.{name}`"), Some(loc)),
        }
    }

    /// Writes constant `s` to writer `%w` now.
    fn jw_raw(&mut self, s: &[u8]) {
        let ix = self.m.bytes(s);
        self.line(&format!(
            "call void @agl_rt_jw_raw(ptr %w, ptr {}, i64 {})",
            text_at(ix),
            s.len()
        ));
    }

    /// Pushes constant `s` as a text piece.
    fn jw_text(&mut self, s: &[u8]) {
        let ix = self.m.bytes(s);
        self.line(&format!(
            "call void @agl_rt_jw_text(ptr %w, ptr {}, i64 {})",
            text_at(ix),
            s.len()
        ));
    }

    /// Pushes the value of type `t` at `p` as a piece codec `c` writes.
    fn jw_push(&mut self, c: CodecId, p: &str, t: &ValTy) {
        let enc = self.m.helper(Helper::JsonEnc(c), t);
        self.line(&format!(
            "call void @agl_rt_jw_push(ptr %w, ptr {enc}, ptr {p})"
        ));
    }

    /// The members of an object, after its `{` and before its `}`: each
    /// field of `fs` by its codec, named by `names`.
    fn jw_members(&mut self, names: &[String], cs: &[CodecId], fs: &[(String, ValTy)]) -> R<()> {
        if names.len() != cs.len() || fs.len() != cs.len() {
            return no("a codec that does not match its type", None);
        }
        for (n, ((name, c), (fp, ft))) in names.iter().zip(cs).zip(fs).enumerate().rev() {
            self.jw_push(*c, fp, ft);
            self.jw_text(member_key(name, n).as_bytes());
        }
        Ok(())
    }

    /// The body of [`Helper::JsonEnc`] `c` for type `t`: writes the value
    /// at `%p` to writer `%w`.
    pub(super) fn json_enc_body(&mut self, t: &ValTy, c: CodecId) -> R<()> {
        let Some(codec) = self.m.prog.codecs.get(c as usize) else {
            return no("a codec that does not exist", None);
        };
        let refuse = |me: &Self| no(format!("`json.encode` of `{}`", me.m.show_ty(t)), None);
        match (codec, t) {
            (Codec::Unit, _) => self.jw_raw(b"[]"),
            (Codec::Bool, ValTy::Bool) => {
                let b = self.t();
                self.line(&format!("{b} = load i1, ptr %p"));
                self.line(&format!("call void @agl_rt_jw_bool(ptr %w, i1 {b})"));
            }
            (Codec::Int(_), ValTy::Int(it)) => {
                let it = *it;
                let x = self.load(t.clone(), "%p")?;
                let wide = self.widen64(&x, it)?;
                let unsigned = i32::from(!super::signed(it));
                self.line(&format!(
                    "call void @agl_rt_jw_int(ptr %w, i64 {wide}, i32 {unsigned})"
                ));
            }
            (Codec::Duration, ValTy::Duration) => {
                let x = self.t();
                self.line(&format!("{x} = load i64, ptr %p"));
                self.line(&format!("call void @agl_rt_jw_int(ptr %w, i64 {x}, i32 0)"));
            }
            (Codec::Instant, ValTy::Instant) => {
                let x = self.t();
                self.line(&format!("{x} = load i64, ptr %p"));
                self.line(&format!("call void @agl_rt_jw_instant(ptr %w, i64 {x})"));
            }
            (Codec::Float(_), ValTy::Float(f)) => {
                let x = self.load(t.clone(), "%p")?;
                let is32 = matches!(f, agl_ir::FloatTy::Float32);
                let d = if is32 {
                    let d = self.t();
                    self.line(&format!("{d} = fpext float {} to double", x.op));
                    d
                } else {
                    x.op
                };
                self.line(&format!(
                    "call void @agl_rt_jw_float(ptr %w, double {d}, i32 {})",
                    i32::from(is32)
                ));
            }
            (Codec::Str, ValTy::Str) => self.line("call void @agl_rt_jw_str(ptr %w, ptr %p)"),
            (Codec::Bytes, ValTy::Bytes) => {
                self.line("call void @agl_rt_jw_bytes(ptr %w, ptr %p)");
            }
            (Codec::List(x), ValTy::List(e)) => {
                let enc = self.m.helper(Helper::JsonEnc(*x), e);
                let es = self.esize(e)?;
                let l = self.t();
                self.line(&format!("{l} = load ptr, ptr %p"));
                self.line(&format!(
                    "call void @agl_rt_jw_list(ptr %w, ptr {l}, i64 {es}, ptr {enc})"
                ));
            }
            (Codec::Set { item, .. }, ValTy::Set(e)) => {
                let enc = self.m.helper(Helper::JsonEnc(*item), e);
                let h = self.t();
                self.line(&format!("{h} = load ptr, ptr %p"));
                self.line(&format!(
                    "call void @agl_rt_jw_tree(ptr %w, ptr {h}, ptr null, ptr {enc}, i64 0, i32 0)"
                ));
            }
            (
                Codec::Map {
                    key, value, object, ..
                },
                ValTy::Map(k, v),
            ) => {
                let venc = self.m.helper(Helper::JsonEnc(*value), v);
                let (kenc, mode) = if *object {
                    ("null".to_string(), 1)
                } else {
                    (self.m.helper(Helper::JsonEnc(*key), k), 2)
                };
                self.jw_tree("%p", &kenc, &venc, k, v, mode)?;
            }
            (Codec::Tuple(cs), ValTy::Tuple(_)) => {
                let (_, vs) = self.parts("%p", t, true)?;
                let fs = vs.into_iter().next().unwrap_or_default();
                if fs.len() != cs.len() {
                    return no("a codec that does not match its type", None);
                }
                self.jw_raw(b"[");
                self.jw_text(b"]");
                for (n, (c, (fp, ft))) in cs.iter().zip(&fs).enumerate().rev() {
                    self.jw_push(*c, fp, ft);
                    if n > 0 {
                        self.jw_text(b",");
                    }
                }
            }
            (Codec::Option { some, wrap }, ValTy::Named { .. }) => {
                let (some, wrap) = (*some, *wrap);
                let (Some(tp), vs) = self.parts("%p", t, true)? else {
                    return refuse(self);
                };
                let Some((pp, pt)) = vs.first().and_then(|f| f.first()).cloned() else {
                    return refuse(self);
                };
                let tag = self.t();
                self.line(&format!("{tag} = load i32, ptr {tp}"));
                let is = self.t();
                self.line(&format!("{is} = icmp eq i32 {tag}, 0"));
                let (yes, none, done) = (
                    self.label("jsome"),
                    self.label("jnone"),
                    self.label("jdone"),
                );
                self.line(&format!("br i1 {is}, label %{yes}, label %{none}"));
                self.start(&yes);
                if wrap {
                    self.jw_raw(b"[");
                    self.jw_text(b"]");
                }
                self.jw_push(some, &pp, &pt);
                self.br(&done);
                self.start(&none);
                self.jw_raw(b"null");
                self.br(&done);
                self.start(&done);
            }
            (Codec::Record { ty, fields, .. }, ValTy::Named { .. }) => {
                let info = self.m.type_info(*ty)?;
                let Shape::Record(names) = &info.shape else {
                    return refuse(self);
                };
                let (_, vs) = self.parts("%p", t, true)?;
                let fs = vs.into_iter().next().unwrap_or_default();
                self.jw_raw(b"{");
                self.jw_text(b"}");
                self.jw_members(names, fields, &fs)?;
            }
            // A newtype is its inner value's JSON (BK-82): field 0, no
            // member of its own.
            (Codec::Newtype { ty, inner, .. }, ValTy::Named { ty: decl, .. }) if ty == decl => {
                let inner = *inner;
                let (_, vs) = self.parts("%p", t, true)?;
                let Some((fp, ft)) = vs.first().and_then(|f| f.first()).cloned() else {
                    return refuse(self);
                };
                self.jw_push(inner, &fp, &ft);
            }
            (Codec::Sum { ty, variants, .. }, ValTy::Named { .. }) => {
                let info = self.m.type_info(*ty)?;
                let Shape::Sum(shape) = &info.shape else {
                    return refuse(self);
                };
                let (Some(tp), vs) = self.parts("%p", t, true)? else {
                    return refuse(self);
                };
                let tag = self.t();
                self.line(&format!("{tag} = load i32, ptr {tp}"));
                let done = self.label("jdone");
                for (i, ((var, cs), fs)) in shape.iter().zip(variants).zip(&vs).enumerate() {
                    let (this, next) = (self.label("jvar"), self.label("jnext"));
                    let is = self.t();
                    self.line(&format!("{is} = icmp eq i32 {tag}, {i}"));
                    self.line(&format!("br i1 {is}, label %{this}, label %{next}"));
                    self.start(&this);
                    self.jw_raw(format!("{{\"tag\":{}", quoted(&var.name)).as_bytes());
                    self.jw_text(b"}");
                    if var.fields.len() != cs.len() || fs.len() != cs.len() {
                        return no("a codec that does not match its type", None);
                    }
                    for ((name, c), (fp, ft)) in var.fields.iter().zip(cs).zip(fs).rev() {
                        self.jw_push(*c, fp, ft);
                        self.jw_text(member_key(name, 1).as_bytes());
                    }
                    self.br(&done);
                    self.start(&next);
                }
                self.br(&done);
                self.start(&done);
            }
            // A refinement is its base type's value (DOC-SPEC 4).
            (Codec::Refine { base, .. }, _) => self.jw_push(*base, "%p", t),
            (Codec::Value, ValTy::Named { .. }) => self.json_value_enc(t, c)?,
            _ => return refuse(self),
        }
        Ok(())
    }

    /// Writes the tree at `at` of type `Map<k, v>` (`mode` 1, an object;
    /// 2, pairs) by encoders `kenc` and `venc`.
    fn jw_tree(
        &mut self,
        at: &str,
        kenc: &str,
        venc: &str,
        k: &ValTy,
        v: &ValTy,
        mode: i32,
    ) -> R<()> {
        let e = self.lty(&ValTy::Tuple(vec![k.clone(), v.clone()]))?;
        let off = self.t();
        self.line(&format!(
            "{off} = getelementptr {e}, ptr null, i32 0, i32 1"
        ));
        let voff = self.t();
        self.line(&format!("{voff} = ptrtoint ptr {off} to i64"));
        let h = self.t();
        self.line(&format!("{h} = load ptr, ptr {at}"));
        self.line(&format!(
            "call void @agl_rt_jw_tree(ptr %w, ptr {h}, ptr {kenc}, ptr {venc}, i64 {voff}, i32 {mode})"
        ));
        Ok(())
    }

    /// The encoder body of `json.Value` `t` (codec `c`): the JSON it
    /// describes, a `Number` by JS-4 (JS-16).
    fn json_value_enc(&mut self, t: &ValTy, c: CodecId) -> R<()> {
        let ValTy::Named { ty, .. } = t else {
            return no("`json.encode` of a `json.Value`", None);
        };
        let info = self.m.type_info(*ty)?;
        let Shape::Sum(shape) = &info.shape else {
            return no("`json.encode` of a `json.Value`", None);
        };
        let (Some(tp), vs) = self.parts("%p", t, true)? else {
            return no("`json.encode` of a `json.Value`", None);
        };
        let me = self.m.helper(Helper::JsonEnc(c), t);
        let tag = self.t();
        self.line(&format!("{tag} = load i32, ptr {tp}"));
        let done = self.label("jdone");
        for (i, (var, fs)) in shape.iter().zip(&vs).enumerate() {
            let (this, next) = (self.label("jvar"), self.label("jnext"));
            let is = self.t();
            self.line(&format!("{is} = icmp eq i32 {tag}, {i}"));
            self.line(&format!("br i1 {is}, label %{this}, label %{next}"));
            self.start(&this);
            let field = fs.first().map(|(p, _)| p.clone()).unwrap_or_default();
            match var.name.as_str() {
                "Null" => self.jw_raw(b"null"),
                "Boolean" => {
                    let b = self.t();
                    self.line(&format!("{b} = load i1, ptr {field}"));
                    self.line(&format!("call void @agl_rt_jw_bool(ptr %w, i1 {b})"));
                }
                "Number" => {
                    let d = self.t();
                    self.line(&format!("{d} = load double, ptr {field}"));
                    self.line(&format!(
                        "call void @agl_rt_jw_float(ptr %w, double {d}, i32 0)"
                    ));
                }
                "Text" => self.line(&format!("call void @agl_rt_jw_str(ptr %w, ptr {field})")),
                "Array" => {
                    let es = self.esize(t)?;
                    let l = self.t();
                    self.line(&format!("{l} = load ptr, ptr {field}"));
                    self.line(&format!(
                        "call void @agl_rt_jw_list(ptr %w, ptr {l}, i64 {es}, ptr {me})"
                    ));
                }
                "Object" => self.jw_tree(&field, "null", &me, &ValTy::Str, t, 1)?,
                other => return no(format!("`json.Value` variant `{other}`"), None),
            }
            self.br(&done);
            self.start(&next);
        }
        self.br(&done);
        self.start(&done);
        Ok(())
    }
}

/// What `agl_rt_jd_expect` checks a node is.
#[derive(Clone, Copy)]
enum Want {
    Array = 0,
    Object = 1,
    Items = 2,
    Pairs = 3,
    One = 4,
    Empty = 5,
}

impl Fn<'_, '_> {
    /// `json.decode<T>(text)` by codec `codec`, or `json.parse(text)` when
    /// `codec` is `None`: `Result<T, json.Error>`, an `Err`'s return trace
    /// started at `loc` (TR-4). A package `cmp` that traps raises here.
    fn json_read(&mut self, text: &V, codec: Option<CodecId>, loc: Loc) -> R<V> {
        let (helper, t, site) = match codec {
            Some(c) => {
                let Some(t) = self.m.codec_ty(c) else {
                    return no("`json.decode`", Some(loc));
                };
                (Helper::JsonDec(c), t, Site::Decode)
            }
            None => (Helper::JsonValue, self.json_ty("Value", loc)?, Site::Parse),
        };
        let et = self.json_ty("Error", loc)?;
        let res = ValTy::Named {
            ty: self.m.prog.prelude.result,
            args: vec![t.clone(), et.clone()],
        };
        let rl = self.lty(&res)?;
        let tl = self.lty(&t)?;
        let slot = self.alloca(&rl);
        let out = self.alloca(&tl);
        let p = self.spill(text)?;
        let at = self.site(loc);
        let trace = self.trace_site(loc, site as usize);
        let h = self.m.helper(helper, &t);
        let (err, d) = (self.t(), self.t());
        self.line(&format!("{err} = call ptr @agl_rt_je_new()"));
        self.line(&format!(
            "{d} = call ptr @agl_rt_jd_read(ptr {p}, ptr {err})"
        ));
        let read = self.t();
        self.line(&format!("{read} = icmp ne ptr {d}, null"));
        let (go, good, bad, raise, failed, done) = (
            self.label("jread"),
            self.label("jgood"),
            self.label("jbad"),
            self.label("jtrap"),
            self.label("jfailed"),
            self.label("jdone"),
        );
        self.line(&format!("br i1 {read}, label %{go}, label %{failed}"));
        self.start(&go);
        let (root, ok) = (self.t(), self.t());
        self.line(&format!("{root} = call i64 @agl_rt_jd_root(ptr {d})"));
        self.line(&format!(
            "{ok} = call i1 {h}(ptr {d}, i64 {root}, ptr {err}, ptr {out}, i32 {at})"
        ));
        self.line(&format!("call void @agl_rt_jd_free(ptr {d})"));
        self.line(&format!("br i1 {ok}, label %{good}, label %{bad}"));
        self.start(&good);
        self.line(&format!("call void @agl_rt_je_free(ptr {err})"));
        let v = self.load(t, &out)?;
        let r = self.build(&res, Some(0), &[v])?;
        self.line(&format!("store {rl} {}, ptr {slot}", r.op));
        self.br(&done);
        self.start(&bad);
        let pend = self.t();
        self.line(&format!("{pend} = call i1 @agl_rt_pending()"));
        self.line(&format!("br i1 {pend}, label %{raise}, label %{failed}"));
        self.start(&raise);
        // A package `cmp` trapped; the decoders released what they built.
        self.line(&format!("call void @agl_rt_je_free(ptr {err})"));
        self.raise()?;
        self.start(&failed);
        let (m, pa) = (self.alloca("%str"), self.alloca("%str"));
        self.line(&format!(
            "call void @agl_rt_je_finish(ptr {err}, ptr {m}, ptr {pa})"
        ));
        let mv = self.load(ValTy::Str, &m)?;
        let pv = self.load(ValTy::Str, &pa)?;
        let e = self.build(&et, None, &[mv, pv])?;
        let r = self.build(&res, Some(1), &[e])?;
        self.line(&format!("store {rl} {}, ptr {slot}", r.op));
        let tp = self.t();
        self.line(&format!(
            "{tp} = getelementptr {rl}, ptr {slot}, i32 0, i32 2"
        ));
        self.line(&format!("call void @agl_trace_push(ptr {tp}, i32 {trace})"));
        self.br(&done);
        self.start(&done);
        self.load(res, &slot)
    }

    /// The std type `json.<name>`.
    fn json_ty(&self, name: &str, loc: Loc) -> R<ValTy> {
        match self.m.prog.std_type(&format!("json.{name}")) {
            Some(ty) => Ok(ValTy::Named {
                ty,
                args: Vec::new(),
            }),
            None => no(format!("`json.{name}`"), Some(loc)),
        }
    }

    /// A pointer to constant `s` and its length.
    fn jconst(&mut self, s: &[u8]) -> (String, usize) {
        let ix = self.m.bytes(s);
        (text_at(ix), s.len())
    }

    /// Calls decoder `h` of type `t` on node `n` into `out`: its `i1`.
    fn jd_call(&mut self, h: Helper, t: &ValTy, n: &str, out: &str) -> String {
        let f = self.m.helper(h, t);
        let ok = self.t();
        self.line(&format!(
            "{ok} = call i1 {f}(ptr %doc, i64 {n}, ptr %err, ptr {out}, i32 %site)"
        ));
        ok
    }

    /// Goes on when `ok`; else emits `undo` and branches to `fail`.
    fn jd_guard(&mut self, ok: &str, fail: &str, undo: impl FnOnce(&mut Self) -> R<()>) -> R<()> {
        let (good, bad) = (self.label("jok"), self.label("jno"));
        self.line(&format!("br i1 {ok}, label %{good}, label %{bad}"));
        self.start(&bad);
        undo(self)?;
        self.br(fail);
        self.start(&good);
        Ok(())
    }

    /// `agl_rt_jd_expect` of node `%n`: the length, failing when it is not
    /// what `w` asks.
    fn jd_expect(&mut self, n: &str, w: Want, want: usize, fail: &str) -> R<String> {
        let len = self.t();
        self.line(&format!(
            "{len} = call i64 @agl_rt_jd_expect(ptr %doc, i64 {n}, ptr %err, i32 {}, i64 {want})",
            w as i32
        ));
        let ok = self.t();
        self.line(&format!("{ok} = icmp sge i64 {len}, 0"));
        self.jd_guard(&ok, fail, |_| Ok(()))?;
        Ok(len)
    }

    /// Releases the value of each type at each place.
    fn jd_release(&mut self, done: &[(String, ValTy)]) -> R<()> {
        for (p, t) in done {
            self.release_at(p, t)?;
        }
        Ok(())
    }

    /// A list of `len` items of `e`, item `i` at `p` decoded by `each(me,
    /// list, i, p)`, which on a failure releases the list (its length the
    /// items decoded so far) and fails.
    fn jd_items(
        &mut self,
        e: &ValTy,
        len: &str,
        mut each: impl FnMut(&mut Self, &str, &str, &str) -> R<()>,
    ) -> R<String> {
        let l = self.new_list(e, len)?;
        let is = self.alloca("i64");
        self.line(&format!("store i64 0, ptr {is}"));
        let (head, body, done) = (
            self.label("jhead"),
            self.label("jitem"),
            self.label("jitems"),
        );
        self.br(&head);
        self.start(&head);
        let (i, more) = (self.t(), self.t());
        self.line(&format!("{i} = load i64, ptr {is}"));
        self.line(&format!("{more} = icmp slt i64 {i}, {len}"));
        self.line(&format!("br i1 {more}, label %{body}, label %{done}"));
        self.start(&body);
        let p = self.elem_ptr_of(&l, e, &i)?;
        each(self, &l, &i, &p)?;
        let next = self.t();
        self.line(&format!("{next} = add i64 {i}, 1"));
        self.set_len(&l, &next);
        self.line(&format!("store i64 {next}, ptr {is}"));
        self.br(&head);
        self.start(&done);
        Ok(l)
    }

    /// Releases list `l` of `e`.
    fn jd_drop_list(&mut self, l: &str, e: &ValTy) -> R<()> {
        self.release(&V {
            op: l.to_string(),
            ty: ValTy::List(Box::new(e.clone())),
        })
    }

    /// The tree of type `t` (a `Set` or `Map`) of the entries of list `l`
    /// in order `ord`, stored to `%out`; list `l` released. Two equal keys
    /// fail with `dup` at the later one's index, or its member name when
    /// `object`.
    fn jd_tree(
        &mut self,
        t: &ValTy,
        l: &str,
        ord: agl_ir::OrdBy,
        dup: &[u8],
        object: Option<&str>,
        fail: &str,
    ) -> R<()> {
        let e = match t {
            ValTy::Set(e) => (**e).clone(),
            ValTy::Map(k, v) => ValTy::Tuple(vec![(**k).clone(), (**v).clone()]),
            _ => return no("a JSON tree of a type that is no Map or Set", None),
        };
        let ctx = self.t();
        self.line(&format!("{ctx} = inttoptr i32 %site to ptr"));
        let d = self.tree_desc_at(t, Some(ord), &ctx)?;
        let hs = self.alloca("ptr");
        let st = self.t();
        self.line(&format!(
            "{st} = call i64 @agl_rt_jd_tree(ptr {l}, ptr {d}, ptr {hs})"
        ));
        self.jd_drop_list(l, &e)?;
        let ok = self.t();
        self.line(&format!("{ok} = icmp eq i64 {st}, -1"));
        let (msg, n) = self.jconst(dup);
        self.jd_guard(&ok, fail, |me| {
            let (twice, pending) = (me.label("jdup"), me.label("jpending"));
            let is = me.t();
            me.line(&format!("{is} = icmp sge i64 {st}, 0"));
            me.line(&format!("br i1 {is}, label %{twice}, label %{pending}"));
            me.start(&pending);
            me.br(fail);
            me.start(&twice);
            me.line(&format!(
                "call void @agl_rt_je_msg(ptr %err, ptr {msg}, i64 {n})"
            ));
            match object {
                Some(o) => me.line(&format!(
                    "call void @agl_rt_je_member(ptr %err, ptr %doc, i64 {o}, i64 {st})"
                )),
                None => me.line(&format!("call void @agl_rt_je_index(ptr %err, i64 {st})")),
            }
            Ok(())
        })?;
        let h = self.t();
        self.line(&format!("{h} = load ptr, ptr {hs}"));
        self.line(&format!("store ptr {h}, ptr %out"));
        Ok(())
    }

    /// The fields `names` of object `%n`, each of `tys` by its codec of
    /// `cs`, in declaration order: a missing `Option` is `None`, another
    /// missing field fails (JS-6).
    fn jd_fields(
        &mut self,
        names: &[String],
        cs: &[CodecId],
        tys: &[ValTy],
        fail: &str,
    ) -> R<Vec<V>> {
        if names.len() != cs.len() || tys.len() != cs.len() {
            return no("a codec that does not match its type", None);
        }
        let mut done: Vec<(String, ValTy)> = Vec::new();
        for ((name, c), ft) in names.iter().zip(cs).zip(tys) {
            let fl = self.lty(ft)?;
            let slot = self.alloca(&fl);
            let (np, nl) = self.jconst(name.as_bytes());
            let mn = self.t();
            self.line(&format!(
                "{mn} = call i64 @agl_rt_jd_member(ptr %doc, i64 %n, ptr {np}, i64 {nl})"
            ));
            let (missing, present, next) = (
                self.label("jmissing"),
                self.label("jpresent"),
                self.label("jfield"),
            );
            let miss = self.t();
            self.line(&format!("{miss} = icmp slt i64 {mn}, 0"));
            self.line(&format!("br i1 {miss}, label %{missing}, label %{present}"));
            self.start(&missing);
            if matches!(
                self.m.prog.codecs.get(*c as usize),
                Some(Codec::Option { .. })
            ) {
                let none = self.build(ft, Some(1), &[])?;
                self.line(&format!("store {fl} {}, ptr {slot}", none.op));
                self.br(&next);
            } else {
                self.jd_release(&done)?;
                self.line(&format!(
                    "call void @agl_rt_je_missing(ptr %err, ptr {np}, i64 {nl})"
                ));
                self.br(fail);
            }
            self.start(&present);
            let ok = self.jd_call(Helper::JsonDec(*c), ft, &mn, &slot);
            let so_far = done.clone();
            self.jd_guard(&ok, fail, |me| {
                me.jd_release(&so_far)?;
                me.line(&format!(
                    "call void @agl_rt_je_name(ptr %err, ptr {np}, i64 {nl})"
                ));
                Ok(())
            })?;
            self.br(&next);
            self.start(&next);
            done.push((slot, ft.clone()));
        }
        done.into_iter().map(|(p, t)| self.load(t, &p)).collect()
    }

    /// Stores `v` to `%out`.
    fn jd_store(&mut self, v: &V) -> R<()> {
        let l = self.lty(&v.ty)?;
        self.line(&format!("store {l} {}, ptr %out", v.op));
        Ok(())
    }

    /// The body of [`Helper::JsonDec`] `c` (or [`Helper::JsonValue`] when
    /// `None`) for type `t`: decodes node `%n` into `%out` and stores true
    /// to `%r`, or fills `%err`, releases what it built and stores false.
    /// A sort whose package `cmp` trapped fails too, the trap pending.
    pub(super) fn json_dec_body(&mut self, t: &ValTy, c: Option<CodecId>) -> R<()> {
        let (fail, end) = (self.label("jfail"), self.label("jend"));
        match c {
            Some(c) => self.json_dec_arm(t, c, &fail)?,
            None => self.json_value_dec(t, &fail)?,
        }
        self.line("store i1 1, ptr %r");
        self.br(&end);
        self.start(&fail);
        self.line("store i1 0, ptr %r");
        self.br(&end);
        self.start(&end);
        Ok(())
    }

    fn json_dec_arm(&mut self, t: &ValTy, c: CodecId, fail: &str) -> R<()> {
        let Some(codec) = self.m.prog.codecs.get(c as usize) else {
            return no("a codec that does not exist", None);
        };
        let refuse = |me: &Self| no(format!("`json.decode` of `{}`", me.m.show_ty(t)), None);
        match (codec, t) {
            (Codec::Value, _) => {
                let ok = self.jd_call(Helper::JsonValue, t, "%n", "%out");
                self.jd_guard(&ok, fail, |_| Ok(()))?;
            }
            (Codec::Unit, _) => {
                self.jd_expect("%n", Want::Empty, 0, fail)?;
            }
            (Codec::Bool, ValTy::Bool) => {
                let b = self.t();
                self.line(&format!(
                    "{b} = call i32 @agl_rt_jd_bool(ptr %doc, i64 %n, ptr %err)"
                ));
                let ok = self.t();
                self.line(&format!("{ok} = icmp sge i32 {b}, 0"));
                self.jd_guard(&ok, fail, |_| Ok(()))?;
                let v = self.t();
                self.line(&format!("{v} = trunc i32 {b} to i1"));
                self.line(&format!("store i1 {v}, ptr %out"));
            }
            (Codec::Int(_), ValTy::Int(it)) => {
                let it = *it;
                let (lo, hi) = it.range();
                self.jd_int(lo, hi, !super::signed(it), it.name(), t, fail)?;
            }
            (Codec::Duration, ValTy::Duration) => {
                let (lo, hi) = agl_ir::IntTy::Int.range();
                self.jd_int(lo, hi, false, "Duration", t, fail)?;
            }
            (Codec::Float(_), ValTy::Float(f)) => {
                let is32 = matches!(f, agl_ir::FloatTy::Float32);
                let s = self.alloca("double");
                let ok = self.t();
                self.line(&format!(
                    "{ok} = call i1 @agl_rt_jd_float(ptr %doc, i64 %n, ptr %err, i32 {}, ptr {s})",
                    i32::from(is32)
                ));
                self.jd_guard(&ok, fail, |_| Ok(()))?;
                let d = self.t();
                self.line(&format!("{d} = load double, ptr {s}"));
                if is32 {
                    let x = self.t();
                    self.line(&format!("{x} = fptrunc double {d} to float"));
                    self.line(&format!("store float {x}, ptr %out"));
                } else {
                    self.line(&format!("store double {d}, ptr %out"));
                }
            }
            (Codec::Str, ValTy::Str) | (Codec::Bytes, ValTy::Bytes) => {
                let mode = i32::from(matches!(t, ValTy::Bytes));
                let ok = self.t();
                self.line(&format!(
                    "{ok} = call i1 @agl_rt_jd_text(ptr %doc, i64 %n, ptr %err, i32 {mode}, ptr %out)"
                ));
                self.jd_guard(&ok, fail, |_| Ok(()))?;
            }
            (Codec::Instant, ValTy::Instant) => {
                let ok = self.t();
                self.line(&format!(
                    "{ok} = call i1 @agl_rt_jd_instant(ptr %doc, i64 %n, ptr %err, ptr %out)"
                ));
                self.jd_guard(&ok, fail, |_| Ok(()))?;
            }
            (Codec::List(x), ValTy::List(e)) => {
                let (x, e) = (*x, (**e).clone());
                let l = self.jd_list(x, &e, fail)?;
                self.line(&format!("store ptr {l}, ptr %out"));
            }
            (Codec::Set { item, ord }, ValTy::Set(e)) => {
                let (item, ord, e) = (*item, *ord, (**e).clone());
                let l = self.jd_list(item, &e, fail)?;
                self.jd_tree(t, &l, ord, b"duplicate item", None, fail)?;
            }
            (
                Codec::Map {
                    key,
                    value,
                    ord,
                    object,
                },
                ValTy::Map(k, v),
            ) => {
                let (key, value, ord, object) = (*key, *value, *ord, *object);
                let (k, v) = ((**k).clone(), (**v).clone());
                self.jd_map(t, (key, &k), (value, &v), ord, object, fail)?;
            }
            (Codec::Tuple(cs), ValTy::Tuple(_)) => {
                let cs = cs.clone();
                self.jd_expect("%n", Want::Items, cs.len(), fail)?;
                let (_, vs) = self.parts("%out", t, true)?;
                let fs = vs.into_iter().next().unwrap_or_default();
                if fs.len() != cs.len() {
                    return no("a codec that does not match its type", None);
                }
                for (i, (c, (fp, ft))) in cs.iter().zip(&fs).enumerate() {
                    let item = self.t();
                    self.line(&format!(
                        "{item} = call i64 @agl_rt_jd_item(ptr %doc, i64 %n, i64 {i})"
                    ));
                    let ok = self.jd_call(Helper::JsonDec(*c), ft, &item, fp);
                    let so_far: Vec<_> = fs.iter().take(i).cloned().collect();
                    self.jd_guard(&ok, fail, |me| {
                        me.jd_release(&so_far)?;
                        me.line(&format!("call void @agl_rt_je_index(ptr %err, i64 {i})"));
                        Ok(())
                    })?;
                }
            }
            (Codec::Option { some, wrap }, ValTy::Named { args, .. }) => {
                let (some, wrap) = (*some, *wrap);
                let Some(st) = args.first().cloned() else {
                    return refuse(self);
                };
                let (null, given, done) = (
                    self.label("jnull"),
                    self.label("jgiven"),
                    self.label("jopt"),
                );
                let k = self.t();
                self.line(&format!("{k} = call i32 @agl_rt_jd_kind(ptr %doc, i64 %n)"));
                let is = self.t();
                self.line(&format!("{is} = icmp eq i32 {k}, 0"));
                self.line(&format!("br i1 {is}, label %{null}, label %{given}"));
                self.start(&null);
                let none = self.build(t, Some(1), &[])?;
                self.jd_store(&none)?;
                self.br(&done);
                self.start(&given);
                let inner = if wrap {
                    self.jd_expect("%n", Want::One, 1, fail)?;
                    let item = self.t();
                    self.line(&format!(
                        "{item} = call i64 @agl_rt_jd_item(ptr %doc, i64 %n, i64 0)"
                    ));
                    item
                } else {
                    "%n".to_string()
                };
                let sl = self.lty(&st)?;
                let slot = self.alloca(&sl);
                let ok = self.jd_call(Helper::JsonDec(some), &st, &inner, &slot);
                self.jd_guard(&ok, fail, |me| {
                    if wrap {
                        me.line("call void @agl_rt_je_index(ptr %err, i64 0)");
                    }
                    Ok(())
                })?;
                let v = self.load(st, &slot)?;
                let s = self.build(t, Some(0), &[v])?;
                self.jd_store(&s)?;
                self.br(&done);
                self.start(&done);
            }
            (
                Codec::Record {
                    ty, fields, holds, ..
                },
                ValTy::Named { .. },
            ) => {
                let fields = fields.clone();
                let info = self.m.type_info(*ty)?;
                let Shape::Record(names) = &info.shape else {
                    return refuse(self);
                };
                self.jd_expect("%n", Want::Object, 0, fail)?;
                let tys = self.m.fields(t, None)?;
                let vals = self.jd_fields(names, &fields, &tys, fail)?;
                if let Some(h) = holds {
                    self.jd_holds(h, names, &vals, fail)?;
                }
                let v = self.build(t, None, &vals)?;
                self.jd_store(&v)?;
            }
            // A newtype decodes its inner value from the same node, adding
            // no path segment (BK-82).
            (Codec::Newtype { ty, inner, .. }, ValTy::Named { ty: decl, .. }) if ty == decl => {
                let inner = *inner;
                let tys = self.m.fields(t, None)?;
                let [ft] = tys.as_slice() else {
                    return refuse(self);
                };
                let fl = self.lty(ft)?;
                let slot = self.alloca(&fl);
                let ok = self.jd_call(Helper::JsonDec(inner), ft, "%n", &slot);
                self.jd_guard(&ok, fail, |_| Ok(()))?;
                let v = self.load(ft.clone(), &slot)?;
                let v = self.build(t, None, &[v])?;
                self.jd_store(&v)?;
            }
            (Codec::Sum { ty, variants, .. }, ValTy::Named { .. }) => {
                let variants = variants.clone();
                let info = self.m.type_info(*ty)?;
                let Shape::Sum(shape) = &info.shape else {
                    return refuse(self);
                };
                self.jd_expect("%n", Want::Object, 0, fail)?;
                let tag = self.t();
                self.line(&format!(
                    "{tag} = call i64 @agl_rt_jd_tag(ptr %doc, i64 %n, ptr %err)"
                ));
                let ok = self.t();
                self.line(&format!("{ok} = icmp sge i64 {tag}, 0"));
                self.jd_guard(&ok, fail, |_| Ok(()))?;
                let done = self.label("jsum");
                for (i, (var, cs)) in shape.iter().zip(&variants).enumerate() {
                    let (np, nl) = self.jconst(var.name.as_bytes());
                    let is = self.t();
                    self.line(&format!(
                        "{is} = call i1 @agl_rt_jd_str_is(ptr %doc, i64 {tag}, ptr {np}, i64 {nl})"
                    ));
                    let (this, next) = (self.label("jvar"), self.label("jnext"));
                    self.line(&format!("br i1 {is}, label %{this}, label %{next}"));
                    self.start(&this);
                    let tys = self.m.fields(t, Some(i))?;
                    let vals = self.jd_fields(&var.fields, cs, &tys, fail)?;
                    let v = self.build(t, Some(i), &vals)?;
                    self.jd_store(&v)?;
                    self.br(&done);
                    self.start(&next);
                }
                self.line(&format!(
                    "call void @agl_rt_je_unknown_tag(ptr %err, ptr %doc, i64 {tag})"
                ));
                self.br(fail);
                self.start(&done);
            }
            (Codec::Refine { name, base, check }, _) => {
                let (name, base, check) = (name.clone(), *base, check.clone());
                let ok = self.jd_call(Helper::JsonDec(base), t, "%n", "%out");
                self.jd_guard(&ok, fail, |_| Ok(()))?;
                self.jd_refine(t, &name, &check, fail)?;
            }
            _ => return refuse(self),
        }
        Ok(())
    }

    /// Runs invariant `h` over the decoded fields `vals` of a record,
    /// named `names`: on a false clause fills `%err` with the values and
    /// the clause; on that and on a trap in it, left pending for
    /// [`Fn::json_read`] to raise, releases the fields and branches to
    /// `fail` (design 937).
    fn jd_holds(&mut self, h: &Holds, names: &[String], vals: &[V], fail: &str) -> R<()> {
        self.m.func(h.func)?;
        let mut args = Vec::with_capacity(vals.len());
        for v in vals {
            args.push(format!("{} {}", self.lty(&v.ty)?, v.op));
        }
        let (deep, go, ran) = (self.t(), self.label("jheld"), self.label("jran"));
        let (caught, failed, broken, ok) = (
            self.label("jcaught"),
            self.label("jtrapped"),
            self.label("jbroken"),
            self.label("jholds"),
        );
        self.line(&format!("{deep} = call i1 @agl_rt_push(i32 %site)"));
        self.line(&format!("br i1 {deep}, label %{failed}, label %{go}"));
        self.start(&go);
        let is = self.t();
        self.line(&format!(
            "{is} = invoke i1 @f{}({}) to label %{ran} unwind label %{caught}",
            h.func,
            args.join(", ")
        ));
        self.start(&caught);
        let lp = self.t();
        self.line(&format!("{lp} = landingpad {{ ptr, i32 }} catch ptr null"));
        self.eh = true;
        self.br(&failed);
        self.start(&failed);
        self.line("call void @agl_rt_set_pending()");
        for v in vals {
            self.release(v)?;
        }
        self.br(fail);
        self.start(&ran);
        self.line("call void @agl_rt_pop()");
        self.line(&format!("br i1 {is}, label %{ok}, label %{broken}"));
        self.start(&broken);
        for (i, (name, v)) in names.iter().zip(vals).enumerate() {
            let sep = if i == 0 { "" } else { ", " };
            self.jd_say(&format!("{sep}{name} = "));
            self.jd_show(v)?;
        }
        self.jd_say(&h.broken());
        for v in vals {
            self.release(v)?;
        }
        self.br(fail);
        self.start(&ok);
        Ok(())
    }

    /// Adds constant `s` to the message in `%err`.
    fn jd_say(&mut self, s: &str) {
        let (p, n) = self.jconst(s.as_bytes());
        self.line(&format!(
            "call void @agl_rt_je_msg(ptr %err, ptr {p}, i64 {n})"
        ));
    }

    /// Adds `v`'s text to the message in `%err`, `the value` when it is
    /// over 60 bytes; a collection of [`UNSHOWN_ITEMS`] is not rendered.
    fn jd_show(&mut self, v: &V) -> R<()> {
        let done = self.label("jsaid");
        let items = match v.ty {
            ValTy::List(_) => Some(self.list_len(&v.op)),
            ValTy::Map(..) | ValTy::Set(_) => {
                let n = self.t();
                self.line(&format!("{n} = call i64 @agl_rt_tree_len(ptr {})", v.op));
                Some(n)
            }
            _ => None,
        };
        if let Some(n) = items {
            let (many, big, shown) = (self.t(), self.label("jmany"), self.label("jshow"));
            self.line(&format!("{many} = icmp sge i64 {n}, {UNSHOWN_ITEMS}"));
            self.line(&format!("br i1 {many}, label %{big}, label %{shown}"));
            self.start(&big);
            self.jd_say("the value");
            self.br(&done);
            self.start(&shown);
        }
        let shown = self.printed(v)?;
        let p = self.spill(&shown)?;
        self.line(&format!("call void @agl_rt_je_shown(ptr %err, ptr {p})"));
        self.release(&shown)?;
        self.br(&done);
        self.start(&done);
        Ok(())
    }

    /// Checks the `t` in `%out`, decoded by a refinement's base, against
    /// `check`; on a miss fills `%err` with `<value> is not a <name>`,
    /// releases the value and branches to `fail` (design 814).
    fn jd_refine(&mut self, t: &ValTy, name: &str, check: &Refine, fail: &str) -> R<()> {
        let (np, nl) = self.jconst(name.as_bytes());
        let v = self.load(t.clone(), "%out")?;
        match (check, t) {
            (&Refine::Int { low, high }, &ValTy::Int(it)) => {
                let (min, max) = it.range();
                let bit = |x: i128| x as i64;
                let lo = bit(low.map_or(min, |l| l.clamp(min, max)));
                let hi = bit(high.map_or(max, |h| h.clamp(min, max)));
                let w = self.widen64(&v, it)?;
                let ok = self.t();
                self.line(&format!(
                    "{ok} = call i1 @agl_rt_jd_refine_int(ptr %err, i64 {w}, i32 {}, i64 {lo}, i64 {hi}, ptr {np}, i64 {nl})",
                    i32::from(!super::signed(it))
                ));
                self.jd_guard(&ok, fail, |_| Ok(()))
            }
            (
                &Refine::Float {
                    low,
                    high,
                    high_inclusive,
                },
                &ValTy::Float(f),
            ) => {
                let is32 = matches!(f, FloatTy::Float32);
                let d = if is32 {
                    let d = self.t();
                    self.line(&format!("{d} = fpext float {} to double", v.op));
                    d
                } else {
                    v.op.clone()
                };
                let bound = |b: Option<f64>| {
                    let k = float_const(b.unwrap_or(0.0), FloatTy::Float);
                    format!("i32 {}, double {k}", i32::from(b.is_some()))
                };
                let ok = self.t();
                self.line(&format!(
                    "{ok} = call i1 @agl_rt_jd_refine_float(ptr %err, double {d}, i32 {}, {}, {}, i32 {}, ptr {np}, i64 {nl})",
                    i32::from(is32),
                    bound(low),
                    bound(high),
                    i32::from(high_inclusive)
                ));
                self.jd_guard(&ok, fail, |_| Ok(()))
            }
            (&Refine::Len { low, high }, _) => {
                let n = match t {
                    ValTy::Str => self.jd_scalars(),
                    ValTy::Bytes => {
                        let n = self.t();
                        self.line(&format!("{n} = extractvalue %str {}, 2", v.op));
                        n
                    }
                    ValTy::List(_) => self.list_len(&v.op),
                    ValTy::Map(..) | ValTy::Set(_) => {
                        let n = self.t();
                        self.line(&format!("{n} = call i64 @agl_rt_tree_len(ptr {})", v.op));
                        n
                    }
                    _ => return no(format!("`json.decode` of `{name}`"), None),
                };
                let ok = self.jd_len_in(&n, low, high);
                let no_ = self.label("jrefno");
                self.jd_refine_step(&ok, &no_);
                let items = matches!(t, ValTy::List(_) | ValTy::Map(..) | ValTy::Set(_));
                self.jd_refine_miss(&v, &no_, items.then_some(n.as_str()), np, nl, fail)
            }
            (
                Refine::Matching {
                    patterns,
                    low,
                    high,
                },
                ValTy::Str,
            ) => {
                let n = self.jd_scalars();
                let ok = self.jd_len_in(&n, *low, *high);
                let no_ = self.label("jrefno");
                self.jd_refine_step(&ok, &no_);
                for p in patterns {
                    let (tp, tl) = self.jconst(&pattern_table(p));
                    let ok = self.t();
                    self.line(&format!(
                        "{ok} = call i1 @agl_rt_pattern_match(ptr {tp}, i64 {tl}, ptr %out)"
                    ));
                    self.jd_refine_step(&ok, &no_);
                }
                self.jd_refine_miss(&v, &no_, None, np, nl, fail)
            }
            _ => no(format!("`json.decode` of `{name}`"), None),
        }
    }

    /// The scalars of the `String` in `%out`.
    fn jd_scalars(&mut self) -> String {
        let n = self.t();
        self.line(&format!("{n} = call i64 @agl_rt_str_len(ptr %out)"));
        n
    }

    /// Whether count `n` lies in `low..=high`, the bounds clamped to `i64`:
    /// `agl-ir`'s `Refine::length_fits`, which `agl run` uses, emitted for
    /// a count known only at run time (a count is never negative and never
    /// over `i64::MAX`, so the clamp changes no answer).
    fn jd_len_in(&mut self, n: &str, low: Option<i128>, high: Option<i128>) -> String {
        let clamp = |x: i128| x.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64;
        let lo = low.map_or(i64::MIN, clamp);
        let hi = high.map_or(i64::MAX, clamp);
        let (a, b, ok) = (self.t(), self.t(), self.t());
        self.line(&format!("{a} = icmp sge i64 {n}, {lo}"));
        self.line(&format!("{b} = icmp sle i64 {n}, {hi}"));
        self.line(&format!("{ok} = and i1 {a}, {b}"));
        ok
    }

    /// Goes on when `ok`, else to block `no_`.
    fn jd_refine_step(&mut self, ok: &str, no_: &str) {
        let go = self.label("jrefok");
        self.line(&format!("br i1 {ok}, label %{go}, label %{no_}"));
        self.start(&go);
    }

    /// Ends a check whose misses branch to block `no_`: there, `<value> is
    /// not a <name>` (the name the constant at `np`, `nl` bytes) goes to
    /// `%err`, `v` is released and the decode fails. When `v` is a
    /// collection, `items` is its item count: from [`UNSHOWN_ITEMS`]
    /// items its text is over 60 bytes, so it is not rendered (the printer
    /// is quadratic in the items) and `the value` is written directly.
    fn jd_refine_miss(
        &mut self,
        v: &V,
        no_: &str,
        items: Option<&str>,
        np: String,
        nl: usize,
        fail: &str,
    ) -> R<()> {
        let yes = self.label("jrefyes");
        self.br(&yes);
        self.start(no_);
        if let Some(n) = items {
            let (many, shown) = (self.t(), self.label("jrefshow"));
            let big = self.label("jrefbig");
            self.line(&format!("{many} = icmp sge i64 {n}, {UNSHOWN_ITEMS}"));
            self.line(&format!("br i1 {many}, label %{big}, label %{shown}"));
            self.start(&big);
            self.line(&format!(
                "call void @agl_rt_je_refine_value(ptr %err, ptr {np}, i64 {nl})"
            ));
            self.release(v)?;
            self.br(fail);
            self.start(&shown);
        }
        let shown = self.printed(v)?;
        let p = self.spill(&shown)?;
        self.line(&format!(
            "call void @agl_rt_je_refine(ptr %err, ptr {p}, ptr {np}, i64 {nl})"
        ));
        self.release(&shown)?;
        self.release(v)?;
        self.br(fail);
        self.start(&yes);
        Ok(())
    }

    /// A whole number in `lo..=hi` into `%out`, of type `t` (`name` in a
    /// range message).
    fn jd_int(
        &mut self,
        lo: i128,
        hi: i128,
        unsigned: bool,
        name: &str,
        t: &ValTy,
        fail: &str,
    ) -> R<()> {
        let (np, nl) = self.jconst(name.as_bytes());
        let s = self.alloca("i64");
        let ok = self.t();
        self.line(&format!(
            "{ok} = call i1 @agl_rt_jd_int(ptr %doc, i64 %n, ptr %err, i64 {}, i64 {}, i32 {}, ptr {np}, i64 {nl}, ptr {s})",
            lo as i64,
            hi as i64,
            i32::from(unsigned)
        ));
        self.jd_guard(&ok, fail, |_| Ok(()))?;
        let x = self.t();
        self.line(&format!("{x} = load i64, ptr {s}"));
        let l = self.lty(t)?;
        if l == "i64" {
            self.line(&format!("store i64 {x}, ptr %out"));
        } else {
            let y = self.t();
            self.line(&format!("{y} = trunc i64 {x} to {l}"));
            self.line(&format!("store {l} {y}, ptr %out"));
        }
        Ok(())
    }

    /// The items of array `%n`, each by codec `x` (helper `JsonValue` when
    /// `None`) as an `e`: a new list.
    fn jd_list_by(&mut self, h: Helper, e: &ValTy, fail: &str) -> R<String> {
        let len = self.jd_expect("%n", Want::Array, 0, fail)?;
        self.jd_items(e, &len, |me, l, i, p| {
            let item = me.t();
            me.line(&format!(
                "{item} = call i64 @agl_rt_jd_item(ptr %doc, i64 %n, i64 {i})"
            ));
            let ok = me.jd_call(h, e, &item, p);
            me.jd_guard(&ok, fail, |me| {
                me.jd_drop_list(l, e)?;
                me.line(&format!("call void @agl_rt_je_index(ptr %err, i64 {i})"));
                Ok(())
            })
        })
    }

    fn jd_list(&mut self, x: CodecId, e: &ValTy, fail: &str) -> R<String> {
        self.jd_list_by(Helper::JsonDec(x), e, fail)
    }

    /// A `Map` of type `t` from object `%n` (`object`) or an array of
    /// pairs, its keys by `key`, its values by `value` (JS-10).
    fn jd_map(
        &mut self,
        t: &ValTy,
        (kc, k): (CodecId, &ValTy),
        (vc, v): (CodecId, &ValTy),
        ord: agl_ir::OrdBy,
        object: bool,
        fail: &str,
    ) -> R<()> {
        let e = ValTy::Tuple(vec![k.clone(), v.clone()]);
        let el = self.lty(&e)?;
        let (w, wants) = if object {
            (Want::Object, 0)
        } else {
            (Want::Pairs, 0)
        };
        let len = self.jd_expect("%n", w, wants, fail)?;
        let l = self.jd_items(&e, &len, |me, l, i, p| {
            let (kn, vn) = (me.t(), me.t());
            if object {
                me.line(&format!(
                    "{kn} = call i64 @agl_rt_jd_key(ptr %doc, i64 %n, i64 {i})"
                ));
                me.line(&format!(
                    "{vn} = call i64 @agl_rt_jd_val(ptr %doc, i64 %n, i64 {i})"
                ));
            } else {
                let pn = me.t();
                me.line(&format!(
                    "{pn} = call i64 @agl_rt_jd_item(ptr %doc, i64 %n, i64 {i})"
                ));
                let len = me.t();
                me.line(&format!(
                    "{len} = call i64 @agl_rt_jd_expect(ptr %doc, i64 {pn}, ptr %err, i32 {}, i64 2)",
                    Want::Items as i32
                ));
                let ok = me.t();
                me.line(&format!("{ok} = icmp sge i64 {len}, 0"));
                me.jd_guard(&ok, fail, |me| {
                    me.jd_drop_list(l, &e)?;
                    me.line(&format!("call void @agl_rt_je_index(ptr %err, i64 {i})"));
                    Ok(())
                })?;
                me.line(&format!(
                    "{kn} = call i64 @agl_rt_jd_item(ptr %doc, i64 {pn}, i64 0)"
                ));
                me.line(&format!(
                    "{vn} = call i64 @agl_rt_jd_item(ptr %doc, i64 {pn}, i64 1)"
                ));
            }
            let (kp, vp) = (me.t(), me.t());
            me.line(&format!("{kp} = getelementptr {el}, ptr {p}, i32 0, i32 0"));
            me.line(&format!("{vp} = getelementptr {el}, ptr {p}, i32 0, i32 1"));
            // The segment of a failure in this entry, innermost first.
            let seg = |me: &mut Self, inner: Option<usize>| {
                if object {
                    me.line(&format!(
                        "call void @agl_rt_je_member(ptr %err, ptr %doc, i64 %n, i64 {i})"
                    ));
                } else {
                    if let Some(x) = inner {
                        me.line(&format!("call void @agl_rt_je_index(ptr %err, i64 {x})"));
                    }
                    me.line(&format!("call void @agl_rt_je_index(ptr %err, i64 {i})"));
                }
            };
            let ok = me.jd_call(Helper::JsonDec(kc), k, &kn, &kp);
            me.jd_guard(&ok, fail, |me| {
                me.jd_drop_list(l, &e)?;
                seg(me, Some(0));
                Ok(())
            })?;
            let ok = me.jd_call(Helper::JsonDec(vc), v, &vn, &vp);
            me.jd_guard(&ok, fail, |me| {
                me.release_at(&kp, k)?;
                me.jd_drop_list(l, &e)?;
                seg(me, Some(1));
                Ok(())
            })
        })?;
        let object_node = object.then_some("%n");
        self.jd_tree(t, &l, ord, b"duplicate key", object_node, fail)
    }

    /// The body of [`Helper::JsonValue`]: node `%n` as a `json.Value`
    /// `t`, a number as a `Float`, an object as a `Map` (`agl-interp`'s
    /// `value_of`).
    fn json_value_dec(&mut self, t: &ValTy, fail: &str) -> R<()> {
        let ValTy::Named { ty, .. } = t else {
            return no("`json.parse`", None);
        };
        let info = self.m.type_info(*ty)?;
        let Shape::Sum(shape) = &info.shape else {
            return no("`json.parse`", None);
        };
        let at = |name: &str| shape.iter().position(|v| v.name == name);
        let (Some(null), Some(boolean), Some(number), Some(text), Some(array), Some(object)) = (
            at("Null"),
            at("Boolean"),
            at("Number"),
            at("Text"),
            at("Array"),
            at("Object"),
        ) else {
            return no("a `json.Value` variant", None);
        };
        let field = |me: &Self, v: usize| -> R<ValTy> {
            me.m.fields(t, Some(v))?
                .into_iter()
                .next()
                .map_or_else(|| no("a `json.Value` variant", None), Ok)
        };
        let k = self.t();
        self.line(&format!("{k} = call i32 @agl_rt_jd_kind(ptr %doc, i64 %n)"));
        let names = [
            "jvnull", "jvfalse", "jvtrue", "jvnum", "jvstr", "jvarr", "jvobj",
        ];
        let ls: Vec<String> = names.iter().map(|n| self.label(n)).collect();
        let done = self.label("jvalue");
        let arms: Vec<String> = ls
            .iter()
            .take(6)
            .enumerate()
            .map(|(i, l)| format!("i32 {i}, label %{l}"))
            .collect();
        let other = ls.get(6).cloned().unwrap_or_default();
        self.line(&format!(
            "switch i32 {k}, label %{other} [ {} ]",
            arms.join(" ")
        ));
        let label = |i: usize| ls.get(i).cloned().unwrap_or_default();
        self.start(&label(0));
        let v = self.build(t, Some(null), &[])?;
        self.jd_store(&v)?;
        self.br(&done);
        for (i, b) in [(1, "false"), (2, "true")] {
            self.start(&label(i));
            let x = V {
                op: b.into(),
                ty: ValTy::Bool,
            };
            let v = self.build(t, Some(boolean), &[x])?;
            self.jd_store(&v)?;
            self.br(&done);
        }
        self.start(&label(3));
        let s = self.alloca("double");
        let ok = self.t();
        self.line(&format!(
            "{ok} = call i1 @agl_rt_jd_float(ptr %doc, i64 %n, ptr %err, i32 0, ptr {s})"
        ));
        self.jd_guard(&ok, fail, |_| Ok(()))?;
        let ft = field(self, number)?;
        let x = self.load(ft, &s)?;
        let v = self.build(t, Some(number), &[x])?;
        self.jd_store(&v)?;
        self.br(&done);
        self.start(&label(4));
        let s = self.alloca("%str");
        self.line(&format!(
            "call i1 @agl_rt_jd_text(ptr %doc, i64 %n, ptr %err, i32 0, ptr {s})"
        ));
        let x = self.load(ValTy::Str, &s)?;
        let v = self.build(t, Some(text), &[x])?;
        self.jd_store(&v)?;
        self.br(&done);
        self.start(&label(5));
        let l = self.jd_list_by(Helper::JsonValue, t, fail)?;
        let lt = field(self, array)?;
        let v = self.build(t, Some(array), &[V { op: l, ty: lt }])?;
        self.jd_store(&v)?;
        self.br(&done);
        self.start(&label(6));
        let mt = field(self, object)?;
        let e = ValTy::Tuple(vec![ValTy::Str, t.clone()]);
        let el = self.lty(&e)?;
        let len = self.jd_expect("%n", Want::Object, 0, fail)?;
        let l = self.jd_items(&e, &len, |me, l, i, p| {
            let (kn, vn, kp, vp) = (me.t(), me.t(), me.t(), me.t());
            me.line(&format!(
                "{kn} = call i64 @agl_rt_jd_key(ptr %doc, i64 %n, i64 {i})"
            ));
            me.line(&format!(
                "{vn} = call i64 @agl_rt_jd_val(ptr %doc, i64 %n, i64 {i})"
            ));
            me.line(&format!("{kp} = getelementptr {el}, ptr {p}, i32 0, i32 0"));
            me.line(&format!("{vp} = getelementptr {el}, ptr {p}, i32 0, i32 1"));
            me.line(&format!(
                "call i1 @agl_rt_jd_text(ptr %doc, i64 {kn}, ptr %err, i32 0, ptr {kp})"
            ));
            let ok = me.jd_call(Helper::JsonValue, t, &vn, &vp);
            me.jd_guard(&ok, fail, |me| {
                me.release_at(&kp, &ValTy::Str)?;
                me.jd_drop_list(l, &e)?;
                me.line(&format!(
                    "call void @agl_rt_je_member(ptr %err, ptr %doc, i64 %n, i64 {i})"
                ));
                Ok(())
            })
        })?;
        // Built into a slot, then the `Object` made of it.
        let hs = self.alloca("ptr");
        self.jd_tree_into(&mt, &l, &hs, fail)?;
        let h = self.load(mt, &hs)?;
        let v = self.build(t, Some(object), &[h])?;
        self.jd_store(&v)?;
        self.br(&done);
        self.start(&done);
        Ok(())
    }

    /// As [`Fn::jd_tree`] in the built-in order, which no two member names
    /// tie in, the tree stored to `into`.
    fn jd_tree_into(&mut self, t: &ValTy, l: &str, into: &str, fail: &str) -> R<()> {
        let ctx = self.t();
        self.line(&format!("{ctx} = inttoptr i32 %site to ptr"));
        let d = self.tree_desc_at(t, Some(agl_ir::OrdBy::Builtin), &ctx)?;
        let st = self.t();
        self.line(&format!(
            "{st} = call i64 @agl_rt_jd_tree(ptr {l}, ptr {d}, ptr {into})"
        ));
        let ValTy::Map(k, v) = t else {
            return no("a JSON object of a type that is no Map", None);
        };
        self.jd_drop_list(l, &ValTy::Tuple(vec![(**k).clone(), (**v).clone()]))?;
        let ok = self.t();
        self.line(&format!("{ok} = icmp eq i64 {st}, -1"));
        self.jd_guard(&ok, fail, |_| Ok(()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The words of `source`'s table.
    fn table_words(source: &str) -> Vec<i32> {
        let p = Pattern::parse(source).expect("pattern parses");
        pattern_table(&p)
            .chunks(4)
            .map(|w| i32::from_le_bytes(w.try_into().expect("whole words")))
            .collect()
    }

    #[test]
    fn pattern_tables_have_the_runtime_layout() {
        // Six instructions, then the class at word 1 + 3 * 6.
        assert_eq!(
            table_words("A-[0-9]{3}"),
            [
                [6].as_slice(),
                &[OP_CHAR, 'A' as i32, 0],
                &[OP_CHAR, '-' as i32, 0],
                &[OP_CLASS, 19, 0],
                &[OP_CLASS, 19, 0],
                &[OP_CLASS, 19, 0],
                &[OP_MATCH, 0, 0],
                &[0, 1, '0' as i32, '9' as i32],
            ]
            .concat()
        );
        // A loop of relative offsets, then the negated class at word 13.
        assert_eq!(
            table_words("[^ ]*"),
            [
                [4].as_slice(),
                &[OP_SPLIT, 1, 3],
                &[OP_CLASS, 13, 0],
                &[OP_JMP, -2, 0],
                &[OP_MATCH, 0, 0],
                &[1, 1, ' ' as i32, ' ' as i32],
            ]
            .concat()
        );
        // No classes: the table ends after the instructions.
        assert_eq!(
            table_words("a.c"),
            [
                [4].as_slice(),
                &[OP_CHAR, 'a' as i32, 0],
                &[OP_ANY, 0, 0],
                &[OP_CHAR, 'c' as i32, 0],
                &[OP_MATCH, 0, 0],
            ]
            .concat()
        );
    }

    #[test]
    fn member_keys_are_quoted_and_comma_led_after_the_first() {
        assert_eq!(member_key("a", 0), "\"a\":");
        assert_eq!(member_key("b\"", 1), ",\"b\\\"\":");
        assert_eq!(quoted("\u{1}"), "\"\\u0001\"");
    }

    /// The cases `agl-rt`'s `write_str` is held to as well.
    const ESCAPES: &[(&str, &str)] = include!("../../../agl-rt/testdata/json_escapes.rs");

    #[test]
    fn keys_quote_as_the_runtime_writes_strings() {
        for (s, want) in ESCAPES {
            assert_eq!(quoted(s), *want, "{s:?}");
        }
    }
}
