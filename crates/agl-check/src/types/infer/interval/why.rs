//! What an interval diagnostic shows (DOC-SPEC 12; design 633): the
//! interval known, the range needed, and where the known one came from.
//! Causes are worked out only when a diagnostic or a query is built, and
//! nothing here feeds the prover's facts: the known interval is the one
//! the proof used, never a narrower one (IMP-13).

use super::{ALL, Change, Fact, How, Iv, MAX_LOOK, Prover, apply, clip};
use crate::items::{Item, ItemKind};
use crate::query::interval::{Answer, Found, Miss};
use crate::types::infer::{Punct, SyntaxKind, Ty, Walk, WalkEvent};
use crate::types::std_sigs::Owner;
use agl_syntax::Span;
use agl_syntax::diag::{
    IntervalWhy, Known, Needed, Range, Related, Want, range_syntax, range_words,
};

/// How many local names the causes of a compound value cite (IX-8).
const MAX_NAMES: usize = 3;
/// How many guards and arms the causes of one read cite, nearest first
/// (IX-11).
const MAX_GUARDS: usize = 4;
/// How many characters of source a cause or a `known` entry quotes.
const MAX_QUOTE: usize = 40;

/// The narrowing causes of one read of a local, collected by
/// [`Prover::narrow`].
pub(super) struct Trace {
    pub(super) out: Vec<Related>,
    /// The local's name, as written at the read.
    name: String,
    /// Its interval before narrowing, and its root type's range and name.
    base: Iv,
    root: Iv,
    root_name: String,
    /// The cited guard whose fact a change ended: its index in `out`, and
    /// whether its fact covered the bound the position needs.
    dead: Option<(usize, bool)>,
    /// Whether the read is a divisor, so a "not 0" fact is cited.
    divisor: bool,
    /// The range the read's position needs, when known: a dead guard whose
    /// fact covered it is cited over a nearer one whose fact did not.
    need: Option<Iv>,
    /// The interval the live guards walked so far give, and whether one of
    /// them gave "not 0": a guard is cited only when it tightens these.
    known: Iv,
    nonzero: bool,
    /// How many guards were cited, how many more narrowed the read but
    /// were not, past [`MAX_GUARDS`], and the first of those.
    cited: usize,
    more: usize,
    more_at: Option<Span>,
}

impl Trace {
    /// Whether a dead guard is still worth reading: the cap leaves room,
    /// and none was cited yet, or the one cited did not cover the needed
    /// bound and a farther one might.
    pub(super) fn wants_dead(&self) -> bool {
        let seeks = self.divisor || self.need.is_some();
        self.cited < MAX_GUARDS
            && match self.dead {
                None => true,
                Some((_, covers)) => seeks && !covers,
            }
    }

    /// Whether a guard whose fact a change ended was cited.
    pub(super) fn cited_dead(&self) -> bool {
        self.dead.is_some()
    }

    /// Whether `own`, a dead guard's interval, would have given the read
    /// what its position needs on a side the live guards leave short: for
    /// a divisor, 0 left out. Every live guard is walked before any dead
    /// one, so `known` is final here.
    fn covers(&self, own: Iv, not_zero: bool) -> bool {
        if self.divisor {
            return not_zero || !own.holds(0);
        }
        self.need.is_some_and(|n| {
            (self.known.lo < n.lo && own.lo >= n.lo) || (self.known.hi > n.hi && own.hi <= n.hi)
        })
    }
}

/// The 1-based line of byte offset `at` in `w`'s file, from its line
/// index: a diagnostic may cite many lines.
fn line_of(w: &Walk<'_, '_>, at: u32) -> u32 {
    w.env
        .units
        .get(w.unit)
        .map_or(1, |u| u.file.line_col(at).line)
}

/// The source of `span` in `src` on one line, clipped to [`MAX_QUOTE`]
/// characters. Only a bounded prefix is read, so quoting stays cheap
/// however large the expression.
fn quote(src: &str, span: Span) -> String {
    let (start, end) = (span.start as usize, span.end as usize);
    let mut cut = end.min(start.saturating_add(MAX_QUOTE * 8));
    while cut > start && !src.is_char_boundary(cut) {
        cut -= 1;
    }
    let text = src.get(start..cut).unwrap_or_default();
    let mut out = clip(
        &text.split_whitespace().collect::<Vec<_>>().join(" "),
        MAX_QUOTE,
    );
    if cut < end && !out.ends_with('…') {
        out.push('…');
    }
    out
}

/// The three parts of E0700 at place `x` of refinement `level`, into
/// which a call may write back any value of `wide` (IX-5): known is
/// `wide`'s range, because is the call. `receiver` when `x` is a `mut
/// self` receiver. `None` when either type has no integer range.
pub(in crate::types::infer) fn written_back(
    w: &Walk<'_, '_>,
    x: u32,
    level: &Ty,
    wide: &Ty,
    receiver: bool,
) -> Option<IntervalWhy> {
    let range = |t: &Ty| {
        w.refined_range(t, 0)
            .map(|(lo, hi)| Iv::new(lo, hi))
            .or_else(|| w.root_range(t))
    };
    let root = w.root_range(level)?;
    let (need, got) = (range(level)?, range(wide)?);
    let span = w.ast.span(x);
    let line = line_of(w, span.start);
    let q = quote(w.ast.src, span);
    let wn = w.name_of(wide);
    let message = if receiver {
        format!("the `mut self` call on line {line} may write back any `{wn}`")
    } else {
        format!("passing `{q}` as `mut {wn}` on line {line} may write back any `{wn}`")
    };
    Some(IntervalWhy {
        known: vec![Known {
            expr: q,
            range: shown(got, root),
            root: w.name_of(&w.env.root(level)),
        }],
        needed: Needed {
            what: Want::Range(shown(need, root)),
            by: format!("`{}`", w.name_of(level)),
        },
        because: vec![Related { span, message }],
    })
}

/// `v` as a diagnostic shows it: a bound equal to `root`'s own is left
/// out; one beyond it, as an overflowing sum has, is shown.
pub(super) fn shown(v: Iv, root: Iv) -> Range {
    (
        (v.lo != root.lo).then_some(v.lo),
        (v.hi != root.hi).then_some(v.hi),
    )
}

/// The IX-4 headline for `subject`, known to lie in `k`, at a position
/// that needs `need`, both within root range `root`.
fn headline(subject: &str, k: Iv, need: Iv, root: Iv) -> String {
    if k.lo == k.hi {
        return format!("{subject} is {}", k.lo);
    }
    if k.hi < need.lo {
        return if need.lo == 0 {
            format!("{subject} is always negative")
        } else {
            format!("{subject} is always less than {}", need.lo)
        };
    }
    if k.lo > need.hi {
        return format!("{subject} is always more than {}", need.hi);
    }
    match (k.lo < need.lo, k.hi > need.hi) {
        (true, false) if need.lo == 0 => format!("{subject} may be negative"),
        (true, false) => format!("{subject} may be less than {}", need.lo),
        (false, true) => format!("{subject} may be more than {}", need.hi),
        _ => format!(
            "{subject} may lie outside {}",
            range_syntax(shown(need, root))
        ),
    }
}

impl Prover<'_, '_, '_> {
    /// The 1-based line of byte offset `at` in this file.
    fn line(&self, at: u32) -> u32 {
        line_of(self.w, at)
    }

    /// The source of node `n` on one line, clipped.
    pub(super) fn quote(&self, n: u32) -> String {
        quote(self.w.ast.src, self.w.ast.span(n))
    }

    /// `n` through parentheses.
    pub(super) fn unparen(&self, mut n: u32) -> u32 {
        while self.kind(n) == Some(SyntaxKind::ParenExpr) {
            match self.w.ast.nodes(n).next() {
                Some(i) => n = i,
                None => break,
            }
        }
        n
    }

    /// The range and name of the root type of `t`.
    pub(super) fn root_of(&self, t: Option<&Ty>) -> (Iv, String) {
        let w = self.w;
        let root = t.and_then(|t| w.root_range(t)).unwrap_or(ALL);
        let name = t.map_or_else(|| "Int".to_string(), |t| w.name_of(&w.env.root(t)));
        (root, name)
    }

    /// How a headline names leaf `n`: as written when it is a name, a
    /// call or a field, else "this value".
    fn subject(&self, n: u32) -> String {
        match self.kind(self.unparen(n)) {
            Some(SyntaxKind::NameExpr | SyntaxKind::CallExpr | SyntaxKind::FieldExpr) => {
                format!("`{}`", self.quote(n))
            }
            _ => "this value".to_string(),
        }
    }

    /// `agl query interval` at byte offset `at` (IX-6): the smallest
    /// expression of integer type that holds it inside a function body
    /// (a function literal's included), with its interval and causes.
    pub(in crate::types::infer) fn query(&mut self, at: u32) -> Answer {
        let w = self.w;
        // The nodes that hold `at` form one ancestor chain; preorder
        // enters the deepest last.
        let mut deepest = None;
        for ev in w.ast.tree().preorder() {
            if let WalkEvent::Enter(n) = ev {
                let s = w.ast.span(n);
                if s.start <= at && at < s.end {
                    deepest = Some(n);
                }
            }
        }
        let mut chain = Vec::new();
        let mut cur = deepest;
        while let Some(n) = cur {
            chain.push(n);
            cur = self.parent(n);
        }
        let in_body = |p: &Self, n: u32| match p.kind(n) {
            Some(SyntaxKind::Lambda) => true,
            Some(SyntaxKind::Block) => p
                .parent(n)
                .is_some_and(|f| p.kind(f) == Some(SyntaxKind::FnDecl)),
            _ => false,
        };
        let Some(body) = chain.iter().position(|&n| in_body(self, n)) else {
            return Err(Miss::OutsideBody);
        };
        for &n in chain.iter().take(body + 1) {
            let expr = matches!(
                self.kind(n),
                Some(
                    SyntaxKind::Literal
                        | SyntaxKind::NameExpr
                        | SyntaxKind::ParenExpr
                        | SyntaxKind::IfExpr
                        | SyntaxKind::MatchExpr
                        | SyntaxKind::BinExpr
                        | SyntaxKind::PrefixExpr
                        | SyntaxKind::FieldExpr
                        | SyntaxKind::CallExpr
                        | SyntaxKind::TryExpr
                        | SyntaxKind::Block
                )
            );
            let int = self
                .ty(n)
                .is_some_and(|t| matches!(w.env.root(t), Ty::Prim(p) if p.is_int()));
            if !expr || !int {
                continue;
            }
            let Some(v) = self.iv(n) else { continue };
            let (root, root_name) = self.root_of(self.ty(n).cloned().as_ref());
            return Ok(Found {
                span: w.ast.span(n),
                known: Known {
                    expr: self.quote(n),
                    range: shown(v, root),
                    root: root_name,
                },
                because: self.explain(n),
            });
        }
        Err(Miss::NoInteger)
    }

    /// The headline and the three parts of E0700 at `leaf`, a value that
    /// site `site` passes on at `expected`, whose level `range` (within
    /// root `root`) the leaf's interval `got` does not lie in.
    pub(super) fn why_refused(
        &mut self,
        site: u32,
        leaf: u32,
        expected: &Ty,
        range: Iv,
        root: Iv,
        got: Option<Iv>,
    ) -> (String, IntervalWhy) {
        let k = got.unwrap_or(root);
        let (_, root_name) = self.root_of(self.ty(leaf).cloned().as_ref());
        let message = headline(&self.subject(leaf), k, range, root);
        let why = IntervalWhy {
            known: vec![Known {
                expr: self.quote(leaf),
                range: shown(k, root),
                root: root_name,
            }],
            needed: Needed {
                what: Want::Range(shown(range, root)),
                by: self.needed_by(site, expected),
            },
            because: {
                // A dead guard is chosen by the bound the read needs only
                // when the read is the leaf itself, not an operand of it.
                let local = self.kind(self.unparen(leaf)) == Some(SyntaxKind::NameExpr);
                self.need_trace = local.then_some(range);
                let b = self.explain(leaf);
                self.need_trace = None;
                b
            },
        };
        (message, why)
    }

    /// The headline and the three parts of E0710 at divisor `d`, whose
    /// interval `v` holds zero.
    pub(super) fn why_divisor(&mut self, d: u32, v: Iv) -> (String, IntervalWhy) {
        let (root, root_name) = self.root_of(self.ty(d).cloned().as_ref());
        let subject = match self.subject(d).as_str() {
            "this value" => "the divisor".to_string(),
            s => format!("the divisor {s}"),
        };
        let gap = if v == Iv::point(0) {
            "is always zero"
        } else {
            "may be zero"
        };
        // A guard is offered only where one can prove the divisor: a
        // local that narrowing reads (NZ-1), not always zero.
        let guardable = self.guardable(d).is_some();
        let message = if v == Iv::point(0) {
            format!("{subject} {gap}")
        } else if guardable {
            format!(
                "{subject} {gap}; take it as `Positive`, or guard it, as in `if {} != 0 {{ … }}`",
                self.quote(d)
            )
        } else {
            format!(
                "{subject} {gap}; take it as `Positive`, or bind it with `let` and guard that name with `!= 0`"
            )
        };
        let why = IntervalWhy {
            known: vec![Known {
                expr: self.quote(d),
                range: shown(v, root),
                root: root_name,
            }],
            needed: Needed {
                what: Want::Clause("!= 0".to_string()),
                by: "a divisor".to_string(),
            },
            because: {
                // Only the divisor's own guards are cited as "not 0", not
                // those of the operands of a computed one.
                self.divisor_trace = guardable;
                let b = self.explain(d);
                self.divisor_trace = false;
                b
            },
        };
        (message, why)
    }

    /// The three parts of E0701 at call `call` for clause `text` of callee
    /// `name`, which reads the parameters whose argument nodes are `args`,
    /// each with its interval.
    pub(super) fn why_requires(
        &mut self,
        call: Span,
        name: &str,
        text: &str,
        args: &[(u32, Option<Iv>)],
    ) -> IntervalWhy {
        let mut known = Vec::new();
        let mut because = Vec::new();
        for &(a, v) in args {
            let (root, root_name) = self.root_of(self.ty(a).cloned().as_ref());
            known.push(Known {
                expr: self.quote(a),
                range: shown(v.unwrap_or(root), root),
                root: root_name,
            });
            because.extend(self.explain(a));
        }
        if args.is_empty() {
            because.push(Related {
                span: call,
                message: "the clause reads no parameter".to_string(),
            });
        }
        let clause = text.strip_prefix("requires ").unwrap_or(text);
        IntervalWhy {
            known,
            needed: Needed {
                what: Want::Clause(clip(clause, 80)),
                by: format!("the `requires` of `{name}`"),
            },
            because,
        }
    }

    /// What requires the value that site `site` passes on at `expected`:
    /// the parameter of a call whose callee resolves, an annotated `let`
    /// or `var`, or else the type.
    fn needed_by(&self, site: u32, expected: &Ty) -> String {
        let w = self.w;
        let tn = w.name_of(expected);
        let fallback = format!("`{tn}`");
        let Some(p) = self.parent(site) else {
            return fallback;
        };
        match self.kind(p) {
            Some(SyntaxKind::Arg) => self.param_of(p).unwrap_or(fallback),
            Some(k @ (SyntaxKind::LetStmt | SyntaxKind::VarStmt)) => {
                let typed = w
                    .ast
                    .nodes(p)
                    .any(|c| self.kind(c).is_some_and(SyntaxKind::is_type));
                let name = if k == SyntaxKind::LetStmt {
                    w.ast.nodes(p).next().map(|b| self.quote(b))
                } else {
                    w.ast.lower(p).map(|t| w.ast.text(t).to_string())
                };
                let kw = if k == SyntaxKind::LetStmt {
                    "let"
                } else {
                    "var"
                };
                match name {
                    Some(name) if typed => format!("`{kw} {name}: {tn}`"),
                    _ => fallback,
                }
            }
            _ => fallback,
        }
    }

    /// "`n: Natural` in `need`" for argument `arg` of a call whose callee
    /// resolves to one function: a package function or method, or a std
    /// function or method. The parameter is found by label or by
    /// position, the receiver not counted.
    fn param_of(&self, arg: u32) -> Option<String> {
        let w = self.w;
        let list = self.parent(arg)?;
        let call = self.parent(list)?;
        let callee = w.ast.nodes(call).next()?;
        let (sig, owner, name) = if let Some(it) = w.facts.items.get(&callee) {
            if it.kind != ItemKind::Fn {
                return None;
            }
            let ast = w.env.ast(it.unit)?;
            let sig = w.env.item_sig(it);
            let owner = sig.receiver.as_ref().map(|(_, t)| w.name_of(t));
            let name = ast.text(ast.lower(it.node)?).to_string();
            (std::rc::Rc::new(sig), owner, name)
        } else {
            let f = w.facts.std.get(&callee)?;
            let member = Owner::named(f.owner).and_then(|o| w.env.std.member(&o.ty(), &f.name));
            let sig = match member {
                Some(s) => s.clone(),
                None => w.env.std.function(f.owner, &f.name)?.clone(),
            };
            (sig, Some(f.owner.to_string()), f.name.clone())
        };
        let label = w.ast.lower(arg).map(|t| w.ast.text(t));
        let param = match label {
            Some(l) => sig.params.iter().find(|p| p.name == l)?,
            None => {
                let i = w.ast.nodes(list).position(|a| a == arg)?;
                sig.params.get(i)?
            }
        };
        let text = match w.facts.items.get(&callee).and_then(|it| w.env.ast(it.unit)) {
            Some(ast) if param.node != 0 => quote(ast.src, ast.span(param.node)),
            _ => format!("{}: {}", param.name, w.name_of(&param.ty)),
        };
        let callee = match owner {
            Some(o) => format!("{o}.{name}"),
            None => name,
        };
        Some(format!("`{text}` in `{callee}`"))
    }

    /// Where the interval of `leaf` came from, one cause a line (IX-2): a
    /// local's own causes; a constant's value; else what the leaf is, then
    /// the causes of the first [`MAX_NAMES`] locals it reads.
    pub(super) fn explain(&mut self, leaf: u32) -> Vec<Related> {
        let w = self.w;
        let n = self.unparen(leaf);
        let span = w.ast.span(n);
        let q = self.quote(n);
        let mut out = Vec::new();
        let tn = self
            .ty(n)
            .map_or_else(|| "Int".to_string(), |t| w.name_of(t));
        let cause = |message: String| Related { span, message };
        // A negated literal is one value, as the prover reads it.
        let negated_literal = self.kind(n) == Some(SyntaxKind::PrefixExpr)
            && self.op(n) == Some(Punct::Minus)
            && w.ast
                .nodes(n)
                .next()
                .is_some_and(|i| self.kind(i) == Some(SyntaxKind::Literal));
        if negated_literal {
            out.push(cause(format!("`{q}` is a literal")));
            return out;
        }
        match self.kind(n) {
            Some(SyntaxKind::NameExpr) => {
                if let Some(&id) = w.res.locals.get(&n) {
                    self.local_causes(n, id, &mut out);
                } else if let Some(&it) = w.facts.items.get(&n)
                    && it.kind == ItemKind::Const
                {
                    out.push(self.const_cause(n, &it));
                }
                return out;
            }
            Some(SyntaxKind::Literal) => {
                out.push(cause(format!("`{q}` is a literal")));
                return out;
            }
            Some(SyntaxKind::FieldExpr) => {
                let m = match w.facts.int_consts.get(&n) {
                    Some(&(v, _)) => format!("`{q}` is {v}"),
                    None => format!("the field `{q}` has type `{tn}`"),
                };
                out.push(cause(m));
                return out;
            }
            Some(SyntaxKind::CallExpr) if !self.computed_call(n) => {
                let callee = w.ast.nodes(n).next().map_or(q, |c| self.quote(c));
                out.push(cause(format!("`{callee}` returns `{tn}`")));
                return out;
            }
            _ => out.push(cause(format!("`{q}` is computed from its operands"))),
        }
        for (r, id) in self.local_reads(n) {
            self.local_causes(r, id, &mut out);
        }
        out
    }

    /// Whether call `n` gets an interval from its operands
    /// ([`Prover::call`]): a lossless conversion, or `min`, `max`, `abs` or
    /// `clamp` on an integer.
    fn computed_call(&self, n: u32) -> bool {
        let w = self.w;
        let Some(callee) = w.ast.nodes(n).next() else {
            return false;
        };
        match self.kind(callee) {
            Some(SyntaxKind::NameExpr) => w.res.conversions.contains_key(&callee),
            Some(SyntaxKind::FieldExpr) => {
                w.facts.std.contains_key(&callee)
                    && w.ast
                        .lower(callee)
                        .is_some_and(|t| matches!(w.ast.text(t), "min" | "max" | "abs" | "clamp"))
            }
            _ => false,
        }
    }

    /// The first [`MAX_NAMES`] distinct locals of an integer type read in
    /// `n`, in source order, each with its first read; function literals
    /// are not entered.
    fn local_reads(&self, n: u32) -> Vec<(u32, usize)> {
        let w = self.w;
        let mut out: Vec<(u32, usize)> = Vec::new();
        let mut work = vec![n];
        let mut look = 0usize;
        while let Some(x) = work.pop() {
            look += 1;
            if look > MAX_LOOK || out.len() >= MAX_NAMES {
                break;
            }
            match self.kind(x) {
                Some(SyntaxKind::Lambda) => continue,
                Some(SyntaxKind::NameExpr) => {
                    if let Some(&id) = w.res.locals.get(&x)
                        && self
                            .ty(x)
                            .is_some_and(|t| matches!(w.env.root(t), Ty::Prim(p) if p.is_int()))
                        && !out.iter().any(|&(_, i)| i == id)
                    {
                        out.push((x, id));
                    }
                }
                _ => {}
            }
            let kids: Vec<u32> = w.ast.nodes(x).collect();
            work.extend(kids.into_iter().rev());
        }
        out
    }

    /// The constant `it` read at `read`, and its value. One in another
    /// file is cited at the read, its text naming the file (IX-7).
    fn const_cause(&mut self, read: u32, it: &Item) -> Related {
        let w = self.w;
        let (root, root_name) = self.root_of(self.ty(read).cloned().as_ref());
        let v = self.iv(read).unwrap_or(root);
        let words = range_words(shown(v, root), &root_name);
        let name = self.quote(read);
        if it.unit == w.unit {
            let span = w
                .ast
                .nodes(it.node)
                .last()
                .map_or(it.span, |i| w.ast.span(i));
            return Related {
                span,
                message: format!("the constant `{name}` is {words}"),
            };
        }
        let place = w.env.units.get(it.unit).map(|u| {
            let lc = u.file.line_col(it.span.start);
            format!(" ({}, line {})", u.file.name(), lc.line)
        });
        Related {
            span: w.ast.span(read),
            message: format!(
                "the constant `{name}`{} is {words}",
                place.unwrap_or_default()
            ),
        }
    }

    /// The causes of read `read` of local `id`: where it starts (a `var`'s
    /// or `mut` parameter's type, a parameter's type, a `let`'s
    /// initializer, a loop's range, a `match` arm), then what narrowed it
    /// there and what ended a narrowing.
    fn local_causes(&mut self, read: u32, id: usize, out: &mut Vec<Related>) {
        let w = self.w;
        let Some(bn) = self.origins.binder(id) else {
            return;
        };
        let name = self.quote(read);
        let ty = w.bindings.get(&id).map(|t| w.tab.settle(t));
        let tn = ty
            .as_ref()
            .map_or_else(|| "Int".to_string(), |t| w.name_of(t));
        let (root, root_name) = self.root_of(ty.as_ref());
        let ((base, _), immutable) = self.binding(id);
        let var = !immutable && self.is_var(id);
        let words = |v: Option<Iv>| range_words(shown(v.unwrap_or(root), root), &root_name);
        let parent = self.parent(bn).and_then(|p| self.kind(p).map(|k| (p, k)));
        let (span, message) = match (self.kind(bn), parent) {
            (Some(SyntaxKind::VarStmt), _) => {
                let span = w
                    .ast
                    .lower(bn)
                    .map_or(w.ast.span(bn), |t| w.ast.token_span(t));
                (span, format!("`{name}` is a var of type `{tn}`"))
            }
            (Some(SyntaxKind::Param | SyntaxKind::LamParam), _) if !immutable => (
                w.ast.span(bn),
                format!("`{name}` is a `mut` parameter of type `{tn}`"),
            ),
            (Some(SyntaxKind::Param | SyntaxKind::LamParam), _) => (
                w.ast.span(bn),
                format!("`{name}` is a parameter of type `{tn}`"),
            ),
            (Some(SyntaxKind::BindPat), Some((p, SyntaxKind::LetStmt))) => {
                match w.ast.nodes(p).last().filter(|&i| i != bn) {
                    Some(init) => (
                        w.ast.span(init),
                        format!(
                            "`{name}` is set to `{}`, which is {}",
                            self.quote(init),
                            words(base)
                        ),
                    ),
                    None => (w.ast.span(bn), format!("`{name}` has type `{tn}`")),
                }
            }
            (Some(SyntaxKind::BindPat), Some((arm, SyntaxKind::MatchArm))) => {
                let line = self.line(w.ast.span(arm).start);
                (
                    w.ast.span(bn),
                    format!(
                        "`{name}` is bound by the arm on line {line}, which leaves {}",
                        words(base)
                    ),
                )
            }
            (Some(SyntaxKind::BindPat), Some((f, SyntaxKind::ForStmt))) => {
                let mut bounds = w.ast.nodes(f).skip(1);
                let span = match (bounds.next(), bounds.next()) {
                    (Some(a), Some(b)) => Span {
                        start: w.ast.span(a).start,
                        end: w.ast.span(b).end,
                    },
                    _ => w.ast.span(bn),
                };
                (
                    span,
                    format!(
                        "`{name}` runs over the range on line {}: {}",
                        self.line(span.start),
                        words(base)
                    ),
                )
            }
            _ => (w.ast.span(bn), format!("`{name}` has type `{tn}`")),
        };
        out.push(Related { span, message });
        let Some(base) = base else {
            return;
        };
        if immutable || var {
            let mut t = Trace {
                out: Vec::new(),
                name,
                base,
                root,
                root_name,
                dead: None,
                divisor: self.divisor_trace,
                need: self.need_trace,
                known: base,
                nonzero: false,
                cited: 0,
                more: 0,
                more_at: None,
            };
            let traced = self.narrow(read, id, base, var, Some(&mut t));
            debug_assert_eq!(
                traced,
                self.narrow(read, id, base, var, None),
                "a trace changed what narrowing proves"
            );
            out.append(&mut t.out);
        }
    }

    /// Cites the guard `src` (`what`, such as "the guard") whose `facts`
    /// narrowed the read; `live` false when a change has since ended them.
    /// Called nearest first. A live source is cited only when it tightens
    /// the interval the live sources walked so far give; past
    /// [`MAX_GUARDS`] it is only counted. Of the dead sources, one is
    /// cited: the nearest whose fact covered the bound the position needs,
    /// else the nearest that narrowed the read at all (IX-11, as amended).
    pub(super) fn trace_guard(
        &self,
        t: &mut Trace,
        src: u32,
        what: &str,
        facts: &[Fact],
        live: bool,
    ) {
        // What the source proves by itself, as its line says.
        let own = apply(t.base, facts);
        // A "not 0" inside the interval leaves it whole; for a divisor it
        // is the fact that counts (NZ-1).
        let not_zero = t.divisor && own.holds(0) && facts.iter().any(|f| matches!(f, Fact::Not(0)));
        let span = self.w.ast.span(src);
        if live {
            let next = apply(t.known, facts);
            let new_zero = not_zero && !t.nonzero && next.holds(0);
            if next == t.known && !new_zero {
                return;
            }
            t.known = next;
            t.nonzero |= not_zero;
            if t.cited >= MAX_GUARDS {
                t.more += 1;
                t.more_at.get_or_insert(span);
                return;
            }
        } else if !t.wants_dead() || (own == t.base && !not_zero) {
            return;
        }
        let line = self.line(span.start);
        let message = match (not_zero, own == t.base) {
            (true, true) => format!("{what} on line {line} proved it is not 0"),
            (true, false) => format!(
                "{what} on line {line} proved {}, and not 0",
                range_words(shown(own, t.root), &t.root_name)
            ),
            _ => format!(
                "{what} on line {line} proved {}",
                range_words(shown(own, t.root), &t.root_name)
            ),
        };
        let cite = Related { span, message };
        if live {
            t.cited += 1;
            t.out.push(cite);
            return;
        }
        let covers = t.covers(own, not_zero);
        match t.dead {
            // A farther dead source replaces the cited one only when its
            // fact covered the needed bound; nothing is cited between them.
            Some((i, false)) if covers => {
                if let Some(slot) = t.out.get_mut(i) {
                    *slot = cite;
                }
                t.dead = Some((i, true));
            }
            Some(_) => {}
            None => {
                t.dead = Some((t.out.len(), covers));
                t.cited += 1;
                t.out.push(cite);
            }
        }
    }

    /// Cites change `c`, which ended the facts of the guards before it,
    /// when one was cited.
    pub(super) fn trace_end(&self, t: &mut Trace, c: Change) {
        if t.dead.is_none() {
            return;
        }
        let span = self.w.ast.span(c.node);
        let line = self.line(span.start);
        let message = match c.how {
            How::Assign(_) => format!("the assignment on line {line} ended it"),
            How::Pass
                if self
                    .parent(c.node)
                    .is_some_and(|p| self.kind(p) == Some(SyntaxKind::Arg)) =>
            {
                format!("passing `{}` as `mut` on line {line} ended it", t.name)
            }
            How::Pass => format!("the `mut self` call on line {line} ended it"),
        };
        t.out.push(Related { span, message });
    }

    /// Cites loop `l`, which changes the `var`, so no fact from before it
    /// holds inside.
    pub(super) fn trace_loop(&self, t: &mut Trace, l: u32) {
        let w = self.w;
        let span = w
            .ast
            .tokens(l)
            .next()
            .map_or(w.ast.span(l), |k| w.ast.token_span(k));
        t.out.push(Related {
            span,
            message: format!(
                "the loop on line {} changes `{}`, so a fact from before it does not hold inside",
                self.line(span.start),
                t.name
            ),
        });
    }

    /// Cites `defer` statement `d`, whose call reads the `var` at block exit.
    pub(super) fn trace_defer(&self, t: &mut Trace, d: u32) {
        t.out.push(Related {
            span: self.w.ast.span(d),
            message: format!("a deferred call reads `{}` at block exit", t.name),
        });
    }

    /// Counts the guards past [`MAX_GUARDS`] that were not cited.
    pub(super) fn trace_more(&self, t: &mut Trace) {
        if let Some(span) = t.more_at {
            t.out.push(Related {
                span,
                message: format!("… and {} more", t.more),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn iv(lo: i128, hi: i128) -> Iv {
        Iv::new(lo, hi)
    }

    #[test]
    fn headlines_say_the_gap() {
        let root = iv(-100, 100);
        let need = iv(0, 9);
        let s = "`x`";
        assert_eq!(headline(s, iv(-5, 5), need, root), "`x` may be negative");
        assert_eq!(
            headline(s, iv(-5, 5), iv(1, 9), root),
            "`x` may be less than 1"
        );
        assert_eq!(headline(s, iv(0, 20), need, root), "`x` may be more than 9");
        assert_eq!(
            headline(s, iv(-5, 20), need, root),
            "`x` may lie outside 0..=9"
        );
        assert_eq!(
            headline(s, iv(-5, -1), need, root),
            "`x` is always negative"
        );
        assert_eq!(
            headline(s, iv(-5, -1), iv(1, 9), root),
            "`x` is always less than 1"
        );
        assert_eq!(
            headline(s, iv(10, 20), need, root),
            "`x` is always more than 9"
        );
        assert_eq!(headline(s, iv(12, 12), need, root), "`x` is 12");
        assert_eq!(headline(s, root, iv(0, 100), root), "`x` may be negative");
    }

    /// Each E0700's known range and causes in `src`.
    fn whys(src: &str) -> Vec<(Range, Vec<String>)> {
        let report = crate::check_package(crate::PackageSource {
            manifest: b"[package]\nname = \"app\"\n".to_vec(),
            files: vec![("src/main.agl".to_string(), src.as_bytes().to_vec())],
        });
        report
            .files
            .iter()
            .flat_map(|f| &f.diagnostics)
            .filter(|d| d.code == "contract-refinement-not-proved")
            .filter_map(|d| d.interval.as_deref())
            .map(|w| {
                let range = w.known.first().map_or((None, None), |k| k.range);
                (range, w.because.iter().map(|r| r.message.clone()).collect())
            })
            .collect()
    }

    #[test]
    fn a_trace_cites_dead_guards_and_keeps_the_proved_interval() {
        // The guard on line 7 is dead after the assignment; the one on line
        // 9 is live. The trace reads both, and known is still at most 5.
        let src = "module app\n\nfn need(n: Natural) -> Natural { n }\n\nfn f(k: Int) -> Natural {\n  var s = k\n  if s >= 0 {\n    s = s - 1\n    if s <= 5 {\n      return need(s)\n    }\n  }\n  return 0\n}\n";
        let got = whys(src);
        let causes = [
            "`s` is a var of type `Int`",
            "the guard on line 9 proved at most 5",
            "the guard on line 7 proved 0 or more",
            "the assignment on line 8 ended it",
        ];
        assert_eq!(
            got,
            vec![((None, Some(5)), causes.map(String::from).to_vec())]
        );
    }

    #[test]
    fn a_read_cites_only_the_guard_its_last_change_ended() {
        let steps = "  if s > 1000 {\n    return 0\n  }\n  s = s - 1\n  t = need(s)\n".repeat(40);
        let src = format!(
            "module app\n\nfn need(n: Natural) -> Natural {{ n }}\n\nfn f(k: Int) -> Natural {{\n  var s = k\n  var t: Natural = 0\n{steps}  return t\n}}\n"
        );
        let got = whys(&src);
        assert_eq!(got.len(), 40);
        // The 40th read: its var, the guard the last assignment ended,
        // and that assignment; none of the 39 guards before.
        let last = got.last().map(|(_, c)| c.clone()).unwrap_or_default();
        assert_eq!(
            last,
            [
                "`s` is a var of type `Int`",
                "the guard on line 203 proved at most 1000",
                "the assignment on line 206 ended it",
            ]
            .map(String::from)
            .to_vec()
        );
    }

    #[test]
    fn past_the_cap_guards_are_counted_nearest_first() {
        let guards: String = (0..7)
            // Farthest first in source, so each one read nearest first
            // tightens what the nearer ones proved.
            .map(|i| format!("  if k > {} {{\n    return 0\n  }}\n", 94 + i))
            .collect();
        let src = format!(
            "module app\n\nfn need(n: Natural) -> Natural {{ n }}\n\nfn f(k: Int) -> Natural {{\n{guards}  return need(k)\n}}\n"
        );
        let got = whys(&src);
        let causes = [
            "`k` is a parameter of type `Int`",
            "the guard on line 24 proved at most 100",
            "the guard on line 21 proved at most 99",
            "the guard on line 18 proved at most 98",
            "the guard on line 15 proved at most 97",
            "… and 3 more",
        ];
        assert_eq!(
            got,
            vec![((None, Some(94)), causes.map(String::from).to_vec())]
        );
    }

    #[test]
    fn a_bound_past_the_root_is_shown() {
        let root = iv(-128, 127);
        assert_eq!(shown(iv(200, 200), root), (Some(200), Some(200)));
        assert_eq!(shown(iv(-128, 300), root), (None, Some(300)));
        assert_eq!(shown(iv(-128, 127), root), (None, None));
    }
}
