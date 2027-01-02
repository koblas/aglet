//! The errors a `_` of a `match` or a `guard let` covers that a pattern
//! could name (spec section 9, "Dropping an error"). Design note 1097.
//!
//! A `_` covers an error when it is the `_` of an `Err(_)`, or when it is
//! over a `Result` that is the matched value or that an arm opens with
//! `Ok(…)` or `Err(…)`. A `..` is a `_` for each field it skips. Each case of
//! the error type with a name is then put in the `_`'s place, and the arms
//! above say whether a value of it can still get there.

use super::super::dropped::{Dropped, Left};
use super::{Ex, Key, Mark, Pat, Walk, Witness};
use crate::types::env::prelude_ctor;
use crate::types::ty::{Def, Ty};
use agl_syntax::SyntaxKind;

/// How many patterns a message lists.
pub(in crate::types::infer) const SHOWN: usize = 3;

/// The named errors a `_` covers.
#[derive(Clone)]
pub(in crate::types::infer) struct Leftover {
    /// The error type of the `Result`.
    pub(in crate::types::infer) error: Ty,
    /// The error type is a type parameter.
    pub(in crate::types::infer) open: bool,
    /// At most [`SHOWN`] patterns that name a part of it, each as this file
    /// writes it: none when the file imports no module that declares one.
    pub(in crate::types::infer) patterns: Vec<String>,
}

/// A part of an error type that a `_` may not drop.
struct Case {
    pat: Pat,
    /// It is a type parameter, which no pattern can name.
    open: bool,
}

/// The `_` that is judged.
#[derive(Clone, Copy)]
struct Wild<'p> {
    /// The pattern it is in, and its place there.
    row: &'p Pat,
    place: &'p Path,
    /// The rows of the arms above.
    above: &'p [Vec<Pat>],
    /// The type of the value matched, as the one column.
    tys: &'p [Ty],
    /// The place of each `Result` that is matched or that an arm opens.
    opened: &'p [Path],
}

/// One step from a value to a part of it.
#[derive(Clone, PartialEq)]
struct Step {
    key: Key,
    arity: usize,
    at: usize,
}

type Path = Vec<Step>;

impl Walk<'_, '_> {
    /// What each `_`, `..` and unused name in `arms` of match `m` covers of
    /// an error. `rows` are the arms' patterns on a value of type `scrut`.
    /// Empty when they are not all understood.
    pub(super) fn covered_errors(
        &self,
        m: u32,
        arms: &[(u32, u32)],
        rows: &[Vec<Pat>],
        scrut: &Ty,
    ) -> Vec<Dropped> {
        let mut opened: Vec<Path> = Vec::new();
        if matches!(scrut, Ty::Named(Def::Prelude("Result"), _)) {
            opened.push(Path::new());
        }
        for p in rows.iter().flatten() {
            for path in paths(p, |p| matches!(p, Pat::Ctor(k, _) if is_result(k))) {
                if !opened.contains(&path) {
                    opened.push(path);
                }
            }
        }
        if opened.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut ex = Ex::default();
        let tys = [scrut.clone()];
        for (i, &(arm, p)) in arms.iter().enumerate() {
            let above = rows.get(..i).unwrap_or_default();
            let errors = self.named_error_parts(p);
            for (at, mark) in self.wild_nodes(p) {
                let span = self.ast.span(at);
                let unused = self.unused_names.contains(&span);
                // A name nothing reads names no error once its fix has made
                // it a `_`.
                let (unread, named): (Vec<u32>, Vec<u32>) = (errors.iter().copied())
                    .filter(|&e| {
                        let e = self.ast.span(e);
                        !(e.start <= span.start && span.end <= e.end)
                    })
                    .partition(|&e| self.unused_names.contains(&self.ast.span(e)));
                // Until then such a name keeps the `_` beside it, so what
                // that `_` would drop counts against the fix of the name.
                let judged = if unused || unread.is_empty() {
                    vec![at]
                } else {
                    unread
                };
                ex.mark = Some(mark);
                let row = self.space(p, &mut ex, 0);
                ex.mark = None;
                let places = paths(&row, |p| matches!(p, Pat::Opaque));
                let [place] = places.as_slice() else {
                    continue;
                };
                let wild = Wild {
                    row: &row,
                    place,
                    above,
                    tys: &tys,
                    opened: &opened,
                };
                for result in &opened {
                    let left = if named.is_empty() {
                        self.left_over(&mut ex, &wild, result)
                    } else {
                        Left::Nothing
                    };
                    if ex.unknown {
                        return Vec::new();
                    }
                    let of = self.matched_local(m, result);
                    out.extend(judged.iter().map(|&at| Dropped {
                        at,
                        left: left.clone(),
                        form: arm,
                        of,
                    }));
                }
            }
        }
        out
    }

    /// The local that the value `m` matches is the name of, or, for a tuple
    /// written there, the one at the place where `path` starts.
    fn matched_local(&self, m: u32, path: &Path) -> Option<usize> {
        let value = self.ast.unparen(self.ast.nodes(m).next()?);
        match self.ast.kind(value) {
            Some(SyntaxKind::TupleExpr) => {
                self.local_at(self.ast.nodes(value).nth(path.first()?.at)?)
            }
            _ => self.local_at(value),
        }
    }

    /// The patterns that name a case of error type `error`, for the `else`
    /// of a `guard let Ok(p)`; `None` when it has no case with a name.
    pub(in crate::types::infer) fn named_errors(&self, error: &Ty) -> Option<Leftover> {
        let cases = self.error_cases(&mut Ex::default(), error);
        (!cases.is_empty()).then(|| Leftover {
            error: error.clone(),
            open: cases.iter().any(|c| c.open),
            patterns: cases
                .into_iter()
                .filter(|c| !c.open)
                .filter_map(|c| self.fix_pattern(&witness(&err(c.pat)), 0))
                .take(SHOWN)
                .collect(),
        })
    }

    /// The `_` patterns in pattern `p`, its names nothing reads, each of
    /// which may become a `_`, and each `..`, once for every field of its
    /// pattern.
    fn wild_nodes(&self, p: u32) -> Vec<(u32, Mark)> {
        let mut out = Vec::new();
        let mut work = vec![p];
        while let Some(n) = work.pop() {
            match self.ast.kind(n) {
                Some(SyntaxKind::WildcardPat) => out.push((n, Mark::Node(n))),
                Some(SyntaxKind::BindPat) if self.unused_names.contains(&self.ast.span(n)) => {
                    out.push((n, Mark::Node(n)));
                }
                Some(SyntaxKind::CtorPat) => {
                    let list = self.ast.node_of(n, SyntaxKind::SubPatList);
                    if let Some(rest) = list.and_then(|l| self.ast.node_of(l, SyntaxKind::RestPat))
                    {
                        let fields = self.pattern_ctor(n).map_or(0, |(_, c)| c.fields.len());
                        out.extend((0..fields).map(|i| (rest, Mark::Skipped(n, i))));
                    }
                    work.extend(list);
                }
                Some(SyntaxKind::TuplePat | SyntaxKind::SubPatList | SyntaxKind::FieldPat) => {
                    work.extend(self.ast.nodes(n));
                }
                _ => {}
            }
        }
        // By place, so that the fields of one `..` stay together.
        out.sort_by_key(|&(n, _)| n);
        out
    }

    /// The `p` of each `Err(p)` in pattern `pat` that is not a `_`.
    fn named_error_parts(&self, pat: u32) -> Vec<u32> {
        let ast = self.ast;
        let mut out = Vec::new();
        let mut work = vec![pat];
        while let Some(n) = work.pop() {
            work.extend(ast.nodes(n));
            if ast.kind(n) != Some(SyntaxKind::CtorPat)
                || ast.qualifier(n).is_some()
                || ast.upper(n).map(|t| ast.text(t)) != Some("Err")
            {
                continue;
            }
            let list = ast.node_of(n, SyntaxKind::SubPatList);
            let part = list
                .and_then(|l| ast.nodes(l).next())
                .and_then(|s| match ast.kind(s) {
                    Some(SyntaxKind::FieldPat) => ast.nodes(s).next(),
                    _ => Some(s),
                });
            out.extend(part.filter(|&s| ast.kind(s) != Some(SyntaxKind::WildcardPat)));
        }
        out
    }

    /// The error type of the `Result` at `result`, when `wild` covers it, and
    /// the pattern of `wild` with each case of that error put in its place.
    fn named_rows(&self, ex: &mut Ex, wild: &Wild<'_>, result: &Path) -> Option<(Ty, Vec<Case>)> {
        // The `_` is the whole of an error, or holds the `Result`.
        let inside = match result.strip_prefix(wild.place.as_slice()) {
            Some(inside) => inside,
            None => match wild.place.strip_prefix(result.as_slice()) {
                Some([step]) if is_err(&step.key) => &[],
                _ => return None,
            },
        };
        let direct = wild.place.len() > result.len();
        let error = self.opened_error(ex, wild.tys.first()?, result)?;
        let rows = (self.error_cases(ex, &error).into_iter())
            .map(|case| {
                let part = if direct { case.pat } else { err(case.pat) };
                Case {
                    pat: put(wild.row, wild.place, &build(inside, part)),
                    open: case.open,
                }
            })
            .collect();
        Some((error, rows))
    }

    /// Whether `row`, written in place of the pattern of `wild`, has no `_`
    /// that drops an error. `false` when that takes too long to say.
    fn passes(&self, ex: &mut Ex, row: &Pat, wild: &Wild<'_>) -> bool {
        let named = paths(row, |p| match p {
            Pat::Ctor(k, args) => is_err(k) && matches!(args.as_slice(), [Pat::Ctor(..)]),
            _ => false,
        });
        for place in paths(row, |p| matches!(p, Pat::Wild)) {
            if named.iter().any(|e| !place.starts_with(e)) {
                continue;
            }
            let part = Wild {
                row,
                place: &place,
                ..*wild
            };
            for result in wild.opened {
                let rows = self.named_rows(ex, &part, result);
                for case in rows.into_iter().flat_map(|(_, rows)| rows) {
                    ex.steps = 0;
                    let left = self.useful(ex, wild.above, &[case.pat], wild.tys);
                    // It gave up on a pattern to show, not on `wild`.
                    ex.gave_up = false;
                    if left {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// The named errors of the `Result` at `result` in a value that reaches
    /// `wild`.
    fn left_over(&self, ex: &mut Ex, wild: &Wild<'_>, result: &Path) -> Left {
        let Some((error, rows)) = self.named_rows(ex, wild, result) else {
            return Left::Nothing;
        };
        let mut found: Option<Leftover> = None;
        for Case { pat, open } in rows {
            let shown = (!open)
                .then(|| self.fix_pattern(&witness(&pat), 0))
                .flatten();
            // Known to be left over, and this case adds nothing to say.
            if found.is_some() && shown.is_none() {
                continue;
            }
            // Each question has the whole budget: one answer in a large
            // `match` must not depend on the others.
            ex.steps = 0;
            let left = self.useful(ex, wild.above, std::slice::from_ref(&pat), wild.tys);
            if ex.gave_up {
                return found.map_or(Left::Unsure, Left::Named);
            }
            if !left {
                continue;
            }
            let shown = shown.filter(|_| self.passes(ex, &pat, wild));
            let all = found.get_or_insert_with(|| Leftover {
                error: error.clone(),
                open,
                patterns: Vec::new(),
            });
            all.patterns.extend(shown);
            if all.patterns.len() >= SHOWN {
                break;
            }
        }
        found.map_or(Left::Nothing, Left::Named)
    }

    /// The error type of the `Result` at `path` in a value of type `t`.
    fn opened_error(&self, ex: &mut Ex, t: &Ty, path: &Path) -> Option<Ty> {
        let mut t = t.clone();
        for s in path {
            t = self.field_tys(ex, &t, &s.key, s.arity).get(s.at)?.clone();
        }
        match self.tab.resolve(&t) {
            Ty::Named(Def::Prelude("Result"), args) => args.get(1).cloned(),
            _ => None,
        }
    }

    /// Each case of error type `error` that a `_` may not drop: a type
    /// parameter, or a variant, a record or a newtype that a pattern in this
    /// module may name. An interface's value, an opaque type of
    /// another module and a type with no constructor have no name.
    fn error_cases(&self, ex: &mut Ex, error: &Ty) -> Vec<Case> {
        let error = self.tab.resolve(error);
        let union = matches!(error, Ty::Union(_));
        // No union has a type parameter as a member.
        if matches!(error, Ty::Param(_)) {
            return vec![Case {
                pat: Pat::Wild,
                open: true,
            }];
        }
        let mut out = Vec::new();
        for m in error.members() {
            let Ty::Named(def, args) = &m else { continue };
            if self.env.is_iface_type(&m) || self.env.refinement_base(&m).is_some() {
                continue;
            }
            for (key, fields) in self.variants(ex, def, args).unwrap_or_default() {
                if !self.may_name(&m, &key) {
                    continue;
                }
                let case = Pat::Ctor(key, vec![Pat::Wild; fields.len()]);
                out.push(Case {
                    pat: if union {
                        Pat::Ctor(Key::Member(m.clone()), vec![case])
                    } else {
                        case
                    },
                    open: false,
                });
            }
        }
        out
    }

    /// Whether a pattern in this module may name constructor `key` of `t`.
    fn may_name(&self, t: &Ty, key: &Key) -> bool {
        let Key::Variant(def, name) = key else {
            return false;
        };
        match def {
            Def::Pkg { module, .. } if *module != self.module => {
                !self.env.opaque(t)
                    && self
                        .env
                        .table(*module)
                        .and_then(|tb| tb.ctors.get(&**name))
                        .is_some_and(|c| c.public)
            }
            Def::Prelude(_) => prelude_ctor(name).is_some(),
            _ => true,
        }
    }
}

fn result_key(name: &str) -> Key {
    Key::Variant(Def::Prelude("Result"), name.into())
}

fn is_result(k: &Key) -> bool {
    matches!(k, Key::Variant(Def::Prelude("Result"), _))
}

fn is_err(k: &Key) -> bool {
    *k == result_key("Err")
}

/// `Err(p)`.
fn err(p: Pat) -> Pat {
    Pat::Ctor(result_key("Err"), vec![p])
}

/// The paths to the parts of `p` that `want` holds for.
fn paths(p: &Pat, want: impl Fn(&Pat) -> bool) -> Vec<Path> {
    let mut out = Vec::new();
    let mut work = vec![(p, Path::new())];
    while let Some((p, path)) = work.pop() {
        if let Pat::Ctor(key, args) = p {
            for (at, a) in args.iter().enumerate().rev() {
                let mut next = path.clone();
                next.push(Step {
                    key: key.clone(),
                    arity: args.len(),
                    at,
                });
                work.push((a, next));
            }
        }
        if want(p) {
            out.push(path);
        }
    }
    out
}

/// A pattern that holds `leaf` at the end of `path` and `_` elsewhere.
fn build(path: &[Step], leaf: Pat) -> Pat {
    path.iter().rev().fold(leaf, |inner, s| {
        let mut args = vec![Pat::Wild; s.arity];
        if let Some(a) = args.get_mut(s.at) {
            *a = inner;
        }
        Pat::Ctor(s.key.clone(), args)
    })
}

/// `p` with `part` at the end of `path`.
fn put(p: &Pat, path: &Path, part: &Pat) -> Pat {
    let mut out = p.clone();
    let mut at = &mut out;
    for s in path {
        let Pat::Ctor(_, args) = at else {
            return p.clone();
        };
        let Some(next) = args.get_mut(s.at) else {
            return p.clone();
        };
        at = next;
    }
    *at = part.clone();
    out
}

/// `p` as a witness, for its spelling.
fn witness(p: &Pat) -> Witness {
    match p {
        Pat::Ctor(k, args) => Witness::Ctor(k.clone(), args.iter().map(witness).collect()),
        Pat::Wild | Pat::Opaque | Pat::Empty => Witness::Wild,
    }
}
