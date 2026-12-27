//! `Char` (DOC-SPEC 4, 7 and 13; design 1005): its members, its patterns
//! and the walk over the characters of a `String` that makes no list.
//!
//! A `Char` is its code point in an `i32`, so its order is the unsigned
//! one. The tests for ASCII are emitted in line; a character past it asks
//! `agl-rt`, which has `core`'s tables as `agl run` does.

use super::list::Traversal;
use super::task::Passes;
use super::{Fn, Loop, Module, R, V, no};
use agl_ir::{Arg, Expr, IntTy, Loc, Pat, ValTy};

/// The LLVM type of a `Char`.
pub(super) const LTY: &str = "i32";

/// The integer type that holds a code point as a `Char` does.
pub(super) const CODE: IntTy = IntTy::UInt32;

const INT: ValTy = ValTy::Int(IntTy::Int);

/// The character of more than one byte at `%p`, whose first byte is `%b`,
/// and how many bytes it takes. A `String` is UTF-8, so nothing is checked,
/// and no byte past the character is read.
const WIDE: &str = "\
define internal { i32, i64 } @agl_char_wide(ptr %p, i8 %b) #0 {
entry:
  %a = zext i8 %b to i32
  %p1 = getelementptr i8, ptr %p, i64 1
  %b1 = load i8, ptr %p1
  %m1 = and i8 %b1, 63
  %c1 = zext i8 %m1 to i32
  %two = icmp ult i32 %a, 224
  br i1 %two, label %w2, label %more
w2:
  %h2 = and i32 %a, 31
  %s2 = shl i32 %h2, 6
  %o2 = or i32 %s2, %c1
  %r2 = insertvalue { i32, i64 } { i32 undef, i64 2 }, i32 %o2, 0
  ret { i32, i64 } %r2
more:
  %p2 = getelementptr i8, ptr %p, i64 2
  %b2 = load i8, ptr %p2
  %m2 = and i8 %b2, 63
  %c2 = zext i8 %m2 to i32
  %t1 = shl i32 %c1, 6
  %low = or i32 %t1, %c2
  %three = icmp ult i32 %a, 240
  br i1 %three, label %w3, label %w4
w3:
  %h3 = and i32 %a, 15
  %s3 = shl i32 %h3, 12
  %o3 = or i32 %s3, %low
  %r3 = insertvalue { i32, i64 } { i32 undef, i64 3 }, i32 %o3, 0
  ret { i32, i64 } %r3
w4:
  %p3 = getelementptr i8, ptr %p, i64 3
  %b3 = load i8, ptr %p3
  %m3 = and i8 %b3, 63
  %c3 = zext i8 %m3 to i32
  %h4 = and i32 %a, 7
  %s4 = shl i32 %h4, 18
  %t4 = shl i32 %low, 6
  %u4 = or i32 %s4, %t4
  %o4 = or i32 %u4, %c3
  %r4 = insertvalue { i32, i64 } { i32 undef, i64 4 }, i32 %o4, 0
  ret { i32, i64 } %r4
}

";

/// `v` with a `Char` read as the integer of its code point.
pub(super) fn code(v: V) -> V {
    match v.ty {
        ValTy::Char => V {
            op: v.op,
            ty: ValTy::Int(CODE),
        },
        _ => v,
    }
}

impl Module<'_> {
    /// The text whose characters a `for` over `items` walks, when that is
    /// `s.chars()` or, with `true`, `s.chars().enumerate()`.
    pub(super) fn char_walk<'e>(&self, items: &'e Expr) -> Option<(&'e Expr, bool)> {
        let member = |e: &'e Expr, owner: &str, name: &str| match e {
            Expr::Std { op, args, .. } => {
                let r = self.prog.std.get(*op as usize)?;
                match args.as_slice() {
                    [Arg::Value(x)] if r.owner == owner && r.name == name => Some(x),
                    _ => None,
                }
            }
            _ => None,
        };
        if let Some(chars) = member(items, "List", "enumerate") {
            return Some((member(chars, "String", "chars")?, true));
        }
        Some((member(items, "String", "chars")?, false))
    }
}

impl Fn<'_, '_> {
    /// `for pat in text.chars() { body }`, or `text.chars().enumerate()`
    /// when `counted`: each pass decodes its character. The loop owns the
    /// text while it runs as [`Fn::for_list`] does a list, so that the body
    /// may assign the variable it was read from.
    pub(super) fn for_chars(
        &mut self,
        pat: &Pat,
        text: &Expr,
        counted: bool,
        body: &Expr,
    ) -> R<()> {
        let s = self.expr(text, None)?;
        match s.ty {
            ValTy::Never => return Ok(()),
            ValTy::Str => {}
            _ => return no("a walk of the characters of this value", None),
        }
        let count = self.traversal(text);
        if count == Traversal::Retain {
            self.retain(&s)?;
        }
        let mut pass = self.loop_open(None, body, Passes::Any)?;
        let strip = pass.take_strip();
        let (buf, off, len) = (self.t(), self.t(), self.t());
        for (r, i) in [(&buf, 0), (&off, 1), (&len, 2)] {
            self.line(&format!("{r} = extractvalue %str {}, {i}", s.op));
        }
        let (first, end) = (self.t(), self.t());
        self.line(&format!("{first} = getelementptr i8, ptr {buf}, i64 {off}"));
        self.line(&format!("{end} = getelementptr i8, ptr {first}, i64 {len}"));
        let (at, index) = (self.alloca("ptr"), self.alloca("i64"));
        self.line(&format!("store ptr {first}, ptr {at}"));
        if counted {
            self.line(&format!("store i64 0, ptr {index}"));
        }
        // The preemption check asks where a stretch of the text ends, so a
        // pass has the one test for both: it has no more characters than
        // bytes.
        let limit = self.alloca("ptr");
        self.stretch(&first, &end, strip, &limit);
        let (head, inner, over, ask, done) = (
            self.label("chars"),
            self.label("cbody"),
            self.label("cover"),
            self.label("cask"),
            self.label("cdone"),
        );
        self.br(&head);
        self.start(&head);
        let (p, to, more) = (self.t(), self.t(), self.t());
        self.line(&format!("{p} = load ptr, ptr {at}"));
        self.line(&format!("{to} = load ptr, ptr {limit}"));
        self.line(&format!("{more} = icmp ult ptr {p}, {to}"));
        self.line(&format!("br i1 {more}, label %{inner}, label %{over}"));
        self.start(&over);
        let all = self.t();
        self.line(&format!("{all} = icmp eq ptr {p}, {end}"));
        self.line(&format!("br i1 {all}, label %{done}, label %{ask}"));
        self.start(&ask);
        // A raise there leaves the loop, which owns the text.
        self.loops.push(Loop {
            cont: head.clone(),
            end: done.clone(),
            depth: self.scopes.len(),
            defers: self.defers.len(),
            count: (count != Traversal::None).then(|| s.clone()),
        });
        let asked = self.asked("@agl_ask()");
        self.loops.pop();
        asked?;
        self.stretch(&p, &end, strip, &limit);
        self.br(&head);
        self.start(&inner);
        let c = self.decode(&p, &at);
        let item = if counted {
            let i = self.load(INT, &index)?;
            let next = self.t();
            self.line(&format!("{next} = add i64 {}, 1", i.op));
            self.line(&format!("store i64 {next}, ptr {index}"));
            self.tuple(&[i, c])?
        } else {
            c
        };
        self.loops.push(Loop {
            // The position is already the next pass's.
            cont: head.clone(),
            end: done.clone(),
            depth: self.scopes.len(),
            defers: self.defers.len(),
            count: (count != Traversal::None).then(|| s.clone()),
        });
        let passed = self.char_pass(pat, &item, &pass, body);
        self.loops.pop();
        passed?;
        self.br(&head);
        self.start(&done);
        if count == Traversal::None {
            return Ok(());
        }
        self.release(&s)
    }

    /// Stores in `limit` where the stretch of `len` bytes from `p` ends, or
    /// `end` if that is nearer.
    fn stretch(&mut self, p: &str, end: &str, len: Option<i128>, limit: &str) {
        let Some(len) = len else {
            self.line(&format!("store ptr {end}, ptr {limit}"));
            return;
        };
        let (to, near, stop) = (self.t(), self.t(), self.t());
        self.line(&format!("{to} = getelementptr i8, ptr {p}, i64 {len}"));
        self.line(&format!("{near} = icmp ult ptr {to}, {end}"));
        self.line(&format!("{stop} = select i1 {near}, ptr {to}, ptr {end}"));
        self.line(&format!("store ptr {stop}, ptr {limit}"));
    }

    /// One pass of a walk whose item is `item`.
    fn char_pass(&mut self, pat: &Pat, item: &V, pass: &super::task::Pass, body: &Expr) -> R<()> {
        self.pass(pass)?;
        let p = self.spill(item)?;
        let (fail, ok) = (self.label("forpat"), self.label("forok"));
        self.pat(pat, &p, &item.ty, &fail)?;
        self.br(&ok);
        self.start(&fail);
        self.line("unreachable");
        self.start(&ok);
        self.expr(body, None)?;
        Ok(())
    }

    /// The character at `p`; stores the address of the one after it in `at`.
    fn decode(&mut self, p: &str, at: &str) -> V {
        self.m.intrinsics.insert(WIDE.into());
        let (one, wide, got) = (
            self.label("ascii"),
            self.label("wide"),
            self.label("decoded"),
        );
        let (b, ascii) = (self.t(), self.t());
        self.line(&format!("{b} = load i8, ptr {p}"));
        self.line(&format!("{ascii} = icmp sgt i8 {b}, -1"));
        self.line(&format!("br i1 {ascii}, label %{one}, label %{wide}"));
        self.start(&one);
        let c1 = self.t();
        self.line(&format!("{c1} = zext i8 {b} to i32"));
        self.br(&got);
        self.start(&wide);
        let (r, c2, n2) = (self.t(), self.t(), self.t());
        self.line(&format!(
            "{r} = call {{ i32, i64 }} @agl_char_wide(ptr {p}, i8 {b})"
        ));
        self.line(&format!("{c2} = extractvalue {{ i32, i64 }} {r}, 0"));
        self.line(&format!("{n2} = extractvalue {{ i32, i64 }} {r}, 1"));
        self.br(&got);
        self.start(&got);
        let (c, n, next) = (self.t(), self.t(), self.t());
        self.line(&format!(
            "{c} = phi i32 [ {c1}, %{one} ], [ {c2}, %{wide} ]"
        ));
        self.line(&format!("{n} = phi i64 [ 1, %{one} ], [ {n2}, %{wide} ]"));
        self.line(&format!("{next} = getelementptr i8, ptr {p}, i64 {n}"));
        self.line(&format!("store ptr {next}, ptr {at}"));
        V {
            op: c,
            ty: ValTy::Char,
        }
    }

    /// Tests that `c` is from `low` to `high`, branching to `fail` when not.
    pub(super) fn char_pat(
        &mut self,
        c: &V,
        (low, high): (char, char),
        inclusive: bool,
        fail: &str,
    ) -> R<()> {
        if c.ty != ValTy::Char {
            return no("this character pattern", None);
        }
        let (low, high) = (u32::from(low), u32::from(high));
        if inclusive && low == high {
            self.test(&format!("icmp eq i32 {}, {low}", c.op), fail);
            return Ok(());
        }
        // One test does for both ends.
        let n = (high + u32::from(inclusive)).saturating_sub(low);
        let from = self.t();
        self.line(&format!("{from} = sub i32 {}, {low}", c.op));
        self.test(&format!("icmp ult i32 {from}, {n}"), fail);
        Ok(())
    }

    /// Whether code point `c` is one of the `n` from `low` on.
    fn within(&mut self, c: &str, low: u32, n: u32) -> String {
        let (d, r) = (self.t(), self.t());
        self.line(&format!("{d} = sub i32 {c}, {low}"));
        self.line(&format!("{r} = icmp ult i32 {d}, {n}"));
        r
    }

    fn either(&mut self, a: &str, b: &str) -> String {
        let r = self.t();
        self.line(&format!("{r} = or i1 {a}, {b}"));
        r
    }

    /// Whether `c` is an ASCII letter: `| 32` makes a capital small and
    /// brings no other character among them.
    fn ascii_letter(&mut self, c: &str) -> String {
        let small = self.t();
        self.line(&format!("{small} = or i32 {c}, 32"));
        self.within(&small, 97, 26)
    }

    /// The test `is_name` of code point `c`, right for an ASCII one, and
    /// the class `agl-rt` knows it by when others can pass it too.
    fn ascii_class(&mut self, name: &str, c: &str) -> Option<(String, Option<i32>)> {
        Some(match name {
            "is_ascii_digit" => (self.within(c, 48, 10), None),
            "is_ascii_alphabetic" => (self.ascii_letter(c), None),
            "is_ascii_alphanumeric" | "is_alphanumeric" => {
                let (l, d) = (self.ascii_letter(c), self.within(c, 48, 10));
                (
                    self.either(&l, &d),
                    (name == "is_alphanumeric").then_some(2),
                )
            }
            "is_alphabetic" => (self.ascii_letter(c), Some(0)),
            "is_numeric" => (self.within(c, 48, 10), Some(1)),
            "is_whitespace" => {
                let (space, line) = (self.within(c, 32, 1), self.within(c, 9, 5));
                (self.either(&space, &line), Some(3))
            }
            "is_uppercase" => (self.within(c, 65, 26), Some(4)),
            "is_lowercase" => (self.within(c, 97, 26), Some(5)),
            _ => return None,
        })
    }

    /// `Char.name` on the evaluated arguments `vals`, receiver first.
    pub(super) fn char_member(&mut self, name: &str, vals: &[V], loc: Loc) -> R<V> {
        let refuse = || no(format!("`Char.{name}`"), Some(loc));
        let yes_no = |op| V {
            op,
            ty: ValTy::Bool,
        };
        match (name, vals) {
            ("of", [n]) if n.ty == INT => {
                // Below the surrogates, or past them.
                let (a, b, d) = (self.t(), self.t(), self.t());
                self.line(&format!("{a} = icmp ult i64 {}, 55296", n.op));
                self.line(&format!("{d} = sub i64 {}, 57344", n.op));
                self.line(&format!("{b} = icmp ult i64 {d}, 1056768"));
                let ok = self.either(&a, &b);
                let c = self.t();
                self.line(&format!("{c} = trunc i64 {} to i32", n.op));
                let c = V {
                    op: c,
                    ty: ValTy::Char,
                };
                self.option(ValTy::Char, &ok, &c)
            }
            ("to_digit", [c, radix]) if radix.ty == INT => {
                let (r, ok) = self.digit(&c.op, &radix.op);
                self.option(INT, &ok, &V { op: r, ty: INT })
            }
            ("upper" | "lower", [c]) => self.text_call(
                &format!("agl_rt_char_{name}"),
                &format!("i32 {}", c.op),
                ValTy::Str,
            ),
            (_, [c]) => {
                let c = c.op.clone();
                let Some((ascii, class)) = self.ascii_class(name, &c) else {
                    return refuse();
                };
                let Some(class) = class else {
                    return Ok(yes_no(ascii));
                };
                let (here, past, end) = (
                    self.label("ischar"),
                    self.label("isother"),
                    self.label("isdone"),
                );
                let small = self.t();
                self.line(&format!("{small} = icmp ult i32 {c}, 128"));
                self.br(&here);
                self.start(&here);
                self.line(&format!("br i1 {small}, label %{end}, label %{past}"));
                self.start(&past);
                let other = self.t();
                self.line(&format!(
                    "{other} = call i1 @agl_rt_char_is(i32 {c}, i32 {class})"
                ));
                self.br(&end);
                self.start(&end);
                let r = self.t();
                self.line(&format!(
                    "{r} = phi i1 [ {ascii}, %{here} ], [ {other}, %{past} ]"
                ));
                Ok(yes_no(r))
            }
            _ => refuse(),
        }
    }

    /// The value of digit `c` in `radix`, and whether it is one: `0` to `9`
    /// and then a letter of either case, below a radix of 2 to 36.
    fn digit(&mut self, c: &str, radix: &str) -> (String, String) {
        let (small, letter, ten) = (self.t(), self.t(), self.t());
        self.line(&format!("{small} = or i32 {c}, 32"));
        self.line(&format!("{letter} = sub i32 {small}, 87"));
        let is_letter = self.within(&small, 97, 26);
        self.line(&format!("{ten} = sub i32 {c}, 48"));
        let is_ten = self.within(c, 48, 10);
        let (v, wide) = (self.t(), self.t());
        self.line(&format!(
            "{v} = select i1 {is_ten}, i32 {ten}, i32 {letter}"
        ));
        self.line(&format!("{wide} = zext i32 {v} to i64"));
        let is_digit = self.either(&is_ten, &is_letter);
        let (d, fits, below) = (self.t(), self.t(), self.t());
        self.line(&format!("{d} = sub i64 {radix}, 2"));
        self.line(&format!("{fits} = icmp ult i64 {d}, 35"));
        self.line(&format!("{below} = icmp ult i64 {wide}, {radix}"));
        let (x, ok) = (self.t(), self.t());
        self.line(&format!("{x} = and i1 {is_digit}, {fits}"));
        self.line(&format!("{ok} = and i1 {x}, {below}"));
        (wide, ok)
    }
}
