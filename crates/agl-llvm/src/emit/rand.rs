//! The simulated `Io`'s `Rand` and `std.rand`'s `Secure` and `Seeded`
//! (DOC-SPEC 13; designs 736-build-sim-rand, 783-build-seeded): each draw
//! an `agl-rt` call (`rand.rs`). A `rand.Secure` is the `Rand` it was
//! built from, the `Io` token, which is never read, and draws from the
//! world's SplitMix64 stream; only a simulated `main` compiles it, as
//! under the real `Io` every member is refused (BK-4, AR-6). A
//! `rand.Seeded` is its own stream's `i64` state; a draw updates the
//! state in the receiver's place (decision BK-79).

use super::{Fn, R, V, no};
use agl_ir::{Arg, FloatTy, IntTy, Loc, ValTy};

const INT: ValTy = ValTy::Int(IntTy::Int);

/// The stream a draw reads: the world's, or the `Seeded` whose state is
/// at the pointer, which the draw updates in place.
#[derive(Clone, Copy)]
enum Src<'a> {
    World,
    Seeded(&'a str),
}

impl Src<'_> {
    /// The runtime function that draws `what` from this stream.
    fn func(self, what: &str) -> String {
        match self {
            Src::World => format!("agl_rt_rand_{what}"),
            Src::Seeded(_) => format!("agl_rt_seeded_{what}"),
        }
    }

    /// The leading parameter and argument: the state's address for a
    /// `Seeded`, nothing for the world's stream.
    fn lead(self) -> Option<(&'static str, String)> {
        match self {
            Src::World => None,
            Src::Seeded(p) => Some(("ptr", format!("ptr {p}"))),
        }
    }
}

/// The member `owner.name` compiled at `loc`, which names its refusal.
#[derive(Clone, Copy)]
struct Member<'a> {
    owner: &'a str,
    name: &'a str,
    loc: Loc,
}

impl Member<'_> {
    fn refuse<T>(self) -> R<T> {
        no(format!("`{}.{}`", self.owner, self.name), Some(self.loc))
    }

    /// Argument `k` of `vals`, refused unless it has type `ty`.
    fn arg(self, vals: &[V], k: usize, ty: &ValTy) -> R<V> {
        match vals.get(k) {
            Some(v) if v.ty == *ty => Ok(v.clone()),
            _ => self.refuse(),
        }
    }
}

impl Fn<'_, '_> {
    /// `owner.name` of `Rand`, `rand.Secure` or a `rand.Seeded`
    /// constructor on the evaluated arguments `vals`, receiver first.
    /// `Seeded.from` needs no `Io`; the rest only a simulated `main`
    /// compiles.
    pub(super) fn rand_member(&mut self, owner: &str, name: &str, vals: &[V], loc: Loc) -> R<V> {
        let who = Member { owner, name, loc };
        if (owner, name) == ("Seeded", "from") {
            // The seed's 64-bit two's complement is the state (RN-1).
            let seed = who.arg(vals, 0, &INT)?;
            return Ok(V {
                op: seed.op,
                ty: ValTy::Seeded,
            });
        }
        if self.m.opts.simulate.is_none() {
            return who.refuse();
        }
        match (owner, name) {
            ("Secure", "from") => who.arg(vals, 0, &ValTy::Io),
            ("Seeded", "from_entropy") => {
                // One output of the world's stream (RN-2, SIM-30).
                who.arg(vals, 0, &ValTy::Io)?;
                let t = self.rand_call(Src::World, "i64", "next", &[]);
                Ok(V {
                    op: t,
                    ty: ValTy::Seeded,
                })
            }
            ("Rand", "bytes") | ("Secure", _) => {
                let rest = vals.get(1..).unwrap_or_default();
                self.draw(Src::World, who, rest)
            }
            _ => who.refuse(),
        }
    }

    /// A `Seeded` draw `name` with `mut` receiver `args[0]`: the value
    /// arguments are evaluated first, in order, then the receiver's place
    /// is found and the runtime updates the state there, as a mutating
    /// call writes its place (BK-77).
    pub(super) fn seeded_member(&mut self, name: &str, args: &[Arg], loc: Loc) -> R<V> {
        let who = Member {
            owner: "Seeded",
            name,
            loc,
        };
        let Some((recv, rest)) = args.split_first() else {
            return who.refuse();
        };
        let mut vals = Vec::new();
        let mut held = Vec::new();
        for a in rest {
            let Arg::Value(x) = a else {
                return who.refuse();
            };
            let w = matches!(name, "int" | "bytes").then_some(INT);
            let v = self.eval(x, w.as_ref())?;
            if matches!(v.ty, ValTy::Never) {
                self.unhold_all(held, false)?;
                return Ok(V::never());
            }
            // Read, not kept: one made here is released after the draw.
            if self.made(x, &v) {
                held.push(self.hold(&v)?);
            }
            vals.push(v);
        }
        let path = self.mut_path(recv, loc)?;
        if path.ty != ValTy::Seeded {
            return who.refuse();
        }
        // Each box on the way is made unique (BK-77), so a copy sharing
        // one keeps its state. The state is a scalar, so there is nothing
        // to mark after the write (GT-7).
        let (slot, _) = self.place_at(&path);
        let r = self.draw(Src::Seeded(&slot), who, &vals);
        let live = r.as_ref().is_ok_and(|v| !matches!(v.ty, ValTy::Never));
        self.unhold_all(held, live)?;
        r
    }

    /// Draw `who` from `src` on the value arguments `vals`, the receiver
    /// not among them.
    fn draw(&mut self, src: Src<'_>, who: Member<'_>, vals: &[V]) -> R<V> {
        let Member { owner, name, loc } = who;
        let arg = |k: usize, ty: &ValTy| who.arg(vals, k, ty);
        match name {
            "bytes" => {
                let n = arg(0, &INT)?;
                self.rand_text(src, "bytes", Some(&n), ValTy::Bytes)
            }
            "hex" | "token" if owner == "Secure" => {
                let n = arg(0, &INT)?;
                self.rand_text(src, name, Some(&n), ValTy::Str)
            }
            "uuid" if owner == "Secure" => self.rand_text(src, "uuid", None, ValTy::Str),
            "float" => Ok(V {
                op: self.rand_call(src, "double", "float", &[]),
                ty: ValTy::Float(FloatTy::Float),
            }),
            "bool" => Ok(V {
                op: self.rand_call(src, "i1", "bool", &[]),
                ty: ValTy::Bool,
            }),
            "int" => {
                let (low, high) = (arg(0, &INT)?, arg(1, &INT)?);
                self.rand_int(src, &low, &high, loc)
            }
            "pick" | "shuffle" => {
                let Some(xs) = vals.first().cloned() else {
                    return who.refuse();
                };
                let ValTy::List(e) = &xs.ty else {
                    return who.refuse();
                };
                let e = (**e).clone();
                if name == "pick" {
                    self.rand_pick(src, &xs, &e)
                } else {
                    self.rand_shuffle(src, &xs, &e)
                }
            }
            "split" if owner == "Seeded" => Ok(V {
                // The child's state is the parent's next output (RN-5).
                op: self.rand_call(src, "i64", "next", &[]),
                ty: ValTy::Seeded,
            }),
            _ => who.refuse(),
        }
    }

    /// Declares `src`'s draw `what`, returning `ret` (`void` for `None`),
    /// and gives its name and the typed argument list: the state's
    /// address for a `Seeded`, then `args`. `out` puts a result pointer
    /// first in the declaration, which the caller passes itself.
    fn rand_decl(
        &mut self,
        src: Src<'_>,
        ret: Option<&str>,
        what: &str,
        out: bool,
        args: &[(&str, &str)],
    ) -> (String, String) {
        let mut ps = Vec::new();
        let mut xs = Vec::new();
        if out {
            ps.push("ptr");
        }
        if let Some((p, x)) = src.lead() {
            ps.push(p);
            xs.push(x);
        }
        for (t, a) in args {
            ps.push(t);
            xs.push(format!("{t} {a}"));
        }
        let f = src.func(what);
        let ret = ret.unwrap_or("void");
        self.m
            .intrinsics
            .insert(format!("declare {ret} @{f}({})\n", ps.join(", ")));
        (f, xs.join(", "))
    }

    /// The `ret` operand of a call of `src`'s draw `what`, declared, on
    /// the arguments `args`, typed.
    fn rand_call(&mut self, src: Src<'_>, ret: &str, what: &str, args: &[(&str, &str)]) -> String {
        let (f, xs) = self.rand_decl(src, Some(ret), what, false, args);
        let t = self.t();
        self.line(&format!("{t} = call {ret} @{f}({xs})"));
        t
    }

    /// A new `ty` (`String` or `Bytes`) from `src`'s draw `what`, given
    /// the count `n` when there is one.
    fn rand_text(&mut self, src: Src<'_>, what: &str, n: Option<&V>, ty: ValTy) -> R<V> {
        let count = n.map(|n| ("i64", n.op.as_str()));
        let (f, xs) = self.rand_decl(src, None, what, true, count.as_slice());
        self.text_call(&f, &xs, ty)
    }

    /// `int(low, high)`; `Contract` when `low > high` (decision SM-15),
    /// with `agl run`'s text, the stream left as it was.
    fn rand_int(&mut self, src: Src<'_>, low: &V, high: &V, loc: Loc) -> R<V> {
        let out = self.alloca("i64");
        let ok = self.rand_call(
            src,
            "i1",
            "int",
            &[("i64", &low.op), ("i64", &high.op), ("ptr", &out)],
        );
        let (bad, got) = (self.label("rbad"), self.label("rok"));
        self.line(&format!("br i1 {ok}, label %{got}, label %{bad}"));
        self.start(&bad);
        let mut msg = self.lit(b"`low <= high` is false; low = ");
        let shown = self.show(low, Some(loc))?;
        msg = self.concat(&msg, &shown)?;
        let sep = self.lit(b", high = ");
        msg = self.concat(&msg, &sep)?;
        let shown = self.show(high, Some(loc))?;
        msg = self.concat(&msg, &shown)?;
        let kind = self.m.cstr("Contract");
        let at = self.m.loc(loc);
        let p = self.spill(&msg)?;
        self.line(&format!(
            "call void @agl_rt_trap(ptr {kind}, ptr {p}, i32 {at})"
        ));
        self.release_at(&p, &ValTy::Str)?;
        self.raise()?;
        self.start(&got);
        self.load(INT, &out)
    }

    /// `pick(items)`: `Some` of the drawn element, retained; `None`, with
    /// no draw, for an empty list (decision RN-4).
    fn rand_pick(&mut self, src: Src<'_>, xs: &V, e: &ValTy) -> R<V> {
        let n = self.list_len(&xs.op);
        let i = self.rand_call(src, "i64", "index", &[("i64", &n)]);
        let ok = self.t();
        self.line(&format!("{ok} = icmp sge i64 {i}, 0"));
        self.opt_elem(&xs.op, e, &ok, &i)
    }

    /// `shuffle(items)`: a shuffled copy, its elements retained as a
    /// list copy's are (decision RN-4).
    fn rand_shuffle(&mut self, src: Src<'_>, xs: &V, e: &ValTy) -> R<V> {
        let n = self.list_len(&xs.op);
        let out = self.new_list(e, &n)?;
        self.copy_elems(&xs.op, "0", &out, "0", &n, e)?;
        self.set_len(&out, &n);
        let es = self.esize(e)?.to_string();
        let args = [("ptr", out.as_str()), ("i64", es.as_str())];
        let (f, ops) = self.rand_decl(src, None, "shuffle", false, &args);
        self.line(&format!("call void @{f}({ops})"));
        Ok(V {
            op: out,
            ty: xs.ty.clone(),
        })
    }
}
