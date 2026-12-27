//! The `String` and `Bytes` members and `std.string`'s joins (DOC-SPEC
//! 13; design 713): calls of `agl-rt`'s `text.rs` over `{ ptr, off, len }`.
//! `Bytes` has the `String` layout: `ptr` at the bytes of a counted
//! buffer whose count is the word before (design 714). Every member
//! returns an owned value: a new buffer, or a view holding one more owner.

use super::{Fn, R, V, no};
use agl_ir::{IntTy, Loc, ValTy};

const INT: ValTy = ValTy::Int(IntTy::Int);

impl Fn<'_, '_> {
    /// A call of runtime function `func`, which writes a `Str` through the
    /// slot it takes before `args`; the result loaded as `ty`.
    pub(super) fn text_call(&mut self, func: &str, args: &str, ty: ValTy) -> R<V> {
        let out = self.take("%str");
        let sep = if args.is_empty() { "" } else { ", " };
        self.line(&format!("call void @{func}(ptr {out}{sep}{args})"));
        let v = self.load(ty, &out)?;
        self.give("%str".into(), out);
        Ok(v)
    }

    /// The byte length of a `String` or `Bytes`.
    fn byte_len(&mut self, v: &V) -> String {
        let n = self.t();
        self.line(&format!("{n} = extractvalue %str {}, 2", v.op));
        n
    }

    /// `owner.name` on the evaluated arguments `vals`, receiver first.
    pub(super) fn text_member(&mut self, owner: &str, name: &str, vals: &[V], loc: Loc) -> R<V> {
        let refuse = || no(format!("`{owner}.{name}`"), Some(loc));
        let mut ps = Vec::new();
        for v in vals {
            ps.push(match v.ty {
                ValTy::Str | ValTy::Bytes => self.spill(v)?,
                _ => v.op.clone(),
            });
        }
        let p = |k: usize| ps.get(k).cloned();
        let (Some(a), recv) = (p(0), vals.first()) else {
            return match (owner, name) {
                ("Bytes", "empty") => {
                    let e = self.lit(b"");
                    Ok(V {
                        op: e.op,
                        ty: ValTy::Bytes,
                    })
                }
                _ => refuse(),
            };
        };
        let Some(recv) = recv.cloned() else {
            return refuse();
        };
        let ty = recv.ty.clone();
        match (owner, name, p(1), p(2)) {
            ("String", "len", ..) => {
                let r = self.t();
                self.line(&format!("{r} = call i64 @agl_rt_str_len(ptr {a})"));
                Ok(V { op: r, ty: INT })
            }
            ("Bytes", "len", ..) => Ok(V {
                op: self.byte_len(&recv),
                ty: INT,
            }),
            ("String", "is_empty", ..) => {
                let n = self.byte_len(&recv);
                let r = self.t();
                self.line(&format!("{r} = icmp eq i64 {n}, 0"));
                Ok(V {
                    op: r,
                    ty: ValTy::Bool,
                })
            }
            ("String", "contains" | "starts_with" | "ends_with", Some(b), _) => {
                let how = match name {
                    "contains" => 0,
                    "starts_with" => 1,
                    _ => 2,
                };
                let r = self.t();
                self.line(&format!(
                    "{r} = call i1 @agl_rt_str_has(ptr {a}, ptr {b}, i32 {how})"
                ));
                Ok(V {
                    op: r,
                    ty: ValTy::Bool,
                })
            }
            ("String", "find", Some(b), _) => {
                let r = self.t();
                self.line(&format!(
                    "{r} = call i64 @agl_rt_str_find(ptr {a}, ptr {b})"
                ));
                self.found(r)
            }
            ("Bytes", "get", Some(i), _) => {
                let r = self.t();
                self.line(&format!(
                    "{r} = call i64 @agl_rt_bytes_get(ptr {a}, i64 {i})"
                ));
                self.found(r)
            }
            ("String" | "Bytes", "slice", Some(from), Some(to)) => {
                let is = i32::from(owner == "Bytes");
                self.text_call(
                    "agl_rt_text_slice",
                    &format!("ptr {a}, i64 {from}, i64 {to}, i32 {is}"),
                    ty,
                )
            }
            ("String" | "Bytes", "compact", ..) => {
                self.text_call("agl_rt_text_compact", &format!("ptr {a}"), ty)
            }
            ("String", "trim", ..) => self.text_call("agl_rt_str_trim", &format!("ptr {a}"), ty),
            ("String", "upper" | "lower", ..) => {
                self.text_call(&format!("agl_rt_str_{name}"), &format!("ptr {a}"), ty)
            }
            ("String", "replace", Some(from), Some(to)) => self.text_call(
                "agl_rt_str_replace",
                &format!("ptr {a}, ptr {from}, ptr {to}"),
                ty,
            ),
            ("String", "split" | "lines" | "scalars" | "chars", b, _) => {
                let (e, args) = match (name, b) {
                    ("split", Some(b)) => (ValTy::Str, format!("ptr {a}, ptr {b}")),
                    ("lines", _) => (ValTy::Str, format!("ptr {a}")),
                    ("scalars", _) => (INT, format!("ptr {a}")),
                    ("chars", _) => (ValTy::Char, format!("ptr {a}")),
                    _ => return refuse(),
                };
                let r = self.t();
                self.line(&format!("{r} = call ptr @agl_rt_str_{name}({args})"));
                Ok(V {
                    op: r,
                    ty: ValTy::List(Box::new(e)),
                })
            }
            // A view of the same buffer, one more owner of it.
            ("String", "to_bytes", ..) => {
                self.retain(&recv)?;
                Ok(V {
                    op: recv.op,
                    ty: ValTy::Bytes,
                })
            }
            ("Bytes", "zeroed", ..) => {
                self.text_call("agl_rt_bytes_zeroed", &format!("i64 {a}"), ValTy::Bytes)
            }
            ("bytes", "to_hex" | "to_base64", ..) => {
                let f = format!("agl_rt_{name}");
                self.text_call(&f, &format!("ptr {a}"), ValTy::Str)
            }
            ("bytes", "from_hex" | "from_base64", ..) => {
                let out = self.alloca("%str");
                let ok = self.t();
                self.line(&format!(
                    "{ok} = call i1 @agl_rt_{name}(ptr {out}, ptr {a})"
                ));
                let b = self.load(ValTy::Bytes, &out)?;
                self.option(ValTy::Bytes, &ok, &b)
            }
            ("Bytes", "to_string", ..) => {
                let ok = self.t();
                self.line(&format!("{ok} = call i1 @agl_rt_bytes_utf8(ptr {a})"));
                let s = V {
                    op: recv.op,
                    ty: ValTy::Str,
                };
                // `Some` holds a view of the same buffer: one more owner.
                let (yes, done) = (self.label("utf8"), self.label("utf8done"));
                self.line(&format!("br i1 {ok}, label %{yes}, label %{done}"));
                self.start(&yes);
                self.retain(&s)?;
                self.br(&done);
                self.start(&done);
                self.option(ValTy::Str, &ok, &s)
            }
            ("string", "from_chars", ..) => {
                self.text_call("agl_rt_from_chars", &format!("ptr {a}"), ValTy::Str)
            }
            ("string", "concat", ..) => {
                self.text_call("agl_rt_str_join", &format!("ptr {a}, ptr null"), ValTy::Str)
            }
            // `Bytes` shares `String`'s layout, and the join copies by
            // byte length, so NUL and non-UTF-8 bytes pass through.
            ("bytes", "concat", ..) => self.text_call(
                "agl_rt_str_join",
                &format!("ptr {a}, ptr null"),
                ValTy::Bytes,
            ),
            ("string" | "bytes", "join", Some(sep), _) => self.text_call(
                "agl_rt_str_join",
                &format!("ptr {a}, ptr {sep}"),
                if owner == "bytes" {
                    ValTy::Bytes
                } else {
                    ValTy::Str
                },
            ),
            _ => refuse(),
        }
    }

    /// `Some(r)` of an `Option<Int>` when `r` is not -1, else `None`.
    fn found(&mut self, r: String) -> R<V> {
        let ok = self.t();
        self.line(&format!("{ok} = icmp sge i64 {r}, 0"));
        self.option(INT, &ok, &V { op: r, ty: INT })
    }
}
