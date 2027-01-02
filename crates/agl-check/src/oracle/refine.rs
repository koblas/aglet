//! What a type accepts, and the refinement rows of DOC-SPEC 3, "Loosened
//! safeguards" (design 1092): a type, a parameter, a field or a result that
//! takes a value it refused before.

use super::diff::{Change, Names, Pair, Row, Side, told, with};
use super::{Part, Type};
use crate::types::{Def, Env, MAX_DEPTH, Prim, Ty, plain};
use agl_ir::Refine;
use agl_syntax::SyntaxKind;

/// What a value of a type may be: the type under its refinements, and what
/// each refinement asks.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shape {
    /// The qualified name of the refinement it is written with, if any.
    pub name: Option<String>,
    /// The name of the type under every refinement, or `tuple`, `union` or
    /// `fn`.
    pub head: String,
    /// What each level of refinement asks.
    pub bounds: Vec<Bound>,
    /// Its type arguments, or its members; a function type's result is last.
    pub args: Vec<Shape>,
}

/// What one level of refinement asks. Each end is inclusive, and `None` is
/// no bound.
#[derive(Clone, Debug, PartialEq)]
pub enum Bound {
    Int {
        low: Option<i128>,
        high: Option<i128>,
    },
    Float {
        low: Option<f64>,
        high: Option<f64>,
        high_inclusive: bool,
    },
    Len {
        low: Option<i128>,
        high: Option<i128>,
    },
    /// The patterns as written, each of which matches the whole text, and
    /// its length.
    Matching {
        patterns: Vec<String>,
        low: Option<i128>,
        high: Option<i128>,
    },
    /// A bound the compiler does not compute: its definition.
    Text(String),
}

/// The shape of type `t`.
pub(super) fn shape(env: &Env<'_>, t: &Ty) -> Shape {
    shape_at(env, t, 0)
}

/// [`shape`], `depth` type arguments down; the checker refuses a type
/// nested as deep as the cap.
fn shape_at(env: &Env<'_>, t: &Ty, depth: usize) -> Shape {
    if depth > MAX_DEPTH {
        return Shape::default();
    }
    let name = env.refinement_base(t).map(|_| key(env, t));
    let mut bounds = Vec::new();
    let mut level = t.clone();
    for _ in 0..=agl_ir::MAX_REFINEMENT_LEVELS {
        let Some(base) = env.refinement_base(&level) else {
            break;
        };
        bounds.extend(bound(env, &level));
        level = base;
    }
    let (head, parts) = match &level {
        Ty::Named(_, args) => (key(env, &level), args.iter().collect()),
        Ty::Tuple(ts) => ("tuple".to_string(), ts.iter().collect()),
        Ty::Union(ts) => ("union".to_string(), ts.iter().collect()),
        Ty::Fn(ps, r) => {
            let parts: Vec<&Ty> = ps.iter().map(|(_, t)| t).chain([r.as_ref()]).collect();
            ("fn".to_string(), parts)
        }
        // Its name says nothing about what it accepts.
        Ty::Param(_) => ("_".to_string(), Vec::new()),
        t => (plain(t), Vec::new()),
    };
    Shape {
        name,
        head,
        bounds,
        args: (parts.into_iter())
            .map(|t| shape_at(env, t, depth + 1))
            .collect(),
    }
}

/// The qualified name of `t`, without its type arguments.
pub(super) fn key(env: &Env<'_>, t: &Ty) -> String {
    match t {
        Ty::Named(Def::Pkg { module, name }, _) => {
            let path = env.pkg.modules.get(*module).map_or("", |m| m.path.as_str());
            format!("{path}.{name}")
        }
        Ty::Named(d, _) => crate::types::def_name(d),
        t => plain(t),
    }
}

/// What refinement `t` asks beside its base; `None` when that is nothing.
fn bound(env: &Env<'_>, t: &Ty) -> Option<Bound> {
    let check = match t {
        Ty::Named(Def::Pkg { module, name }, _) => {
            let (unit, decl) = env.type_decl(*module, name)?;
            match crate::lower::own_check(env, unit, decl) {
                Some(r) => r,
                None => {
                    let ast = env.ast(unit)?;
                    let def = ast.node_of(decl, SyntaxKind::RefineDef)?;
                    let text = ast.one_line(ast.span(def));
                    return (!text.ends_with("in ..")).then_some(Bound::Text(text));
                }
            }
        }
        t => crate::lower::refinement_of_type(env, t)?,
    };
    Some(match check {
        Refine::Int { low, high } => Bound::Int { low, high },
        Refine::Float {
            low,
            high,
            high_inclusive,
        } => Bound::Float {
            low,
            high,
            high_inclusive,
        },
        Refine::Len { low, high } => Bound::Len { low, high },
        Refine::Matching {
            patterns,
            low,
            high,
        } => Bound::Matching {
            patterns: patterns.iter().map(|p| p.source().to_string()).collect(),
            low,
            high,
        },
    })
}

/// The ends of a range, `None` for an open one.
type Ends = (Option<i128>, Option<i128>);

/// The values in both `a` and `b`.
fn meet(a: Ends, b: Ends) -> Ends {
    let low = a.0.max(b.0);
    let high = match (a.1, b.1) {
        (Some(x), Some(y)) => Some(x.min(y)),
        (x, y) => x.or(y),
    };
    (low, high)
}

/// Whether every value of `inner` is one of `outer`.
fn within(inner: Ends, outer: Ends) -> bool {
    outer.0.is_none_or(|o| inner.0.is_some_and(|i| i >= o))
        && outer.1.is_none_or(|o| inner.1.is_some_and(|i| i <= o))
}

impl Shape {
    /// The integers it accepts, when it is an integer type.
    fn ints(&self) -> Ends {
        let all = Prim::from_name(&self.head).and_then(Prim::int_range);
        let all = (all.map(|r| r.0), all.map(|r| r.1));
        (self.bounds.iter()).fold(all, |ends, b| match b {
            Bound::Int { low, high } => meet(ends, (*low, *high)),
            _ => ends,
        })
    }

    /// The lengths it accepts.
    fn lengths(&self) -> Ends {
        (self.bounds.iter()).fold((Some(0), None), |ends, b| match b {
            Bound::Len { low, high } | Bound::Matching { low, high, .. } => {
                meet(ends, (*low, *high))
            }
            _ => ends,
        })
    }

    /// Whether its floats all lie between `low` and `high`.
    fn floats_within(&self, low: Option<f64>, high: Option<f64>, inclusive: bool) -> bool {
        let low_held = low.is_none_or(|l| {
            (self.bounds.iter()).any(|b| matches!(b, Bound::Float { low: Some(x), .. } if *x >= l))
        });
        let high_held = high.is_none_or(|h| {
            self.bounds.iter().any(|b| {
                matches!(b, Bound::Float { high: Some(x), high_inclusive, .. }
                    if *x < h || (*x <= h && (inclusive || !high_inclusive)))
            })
        });
        low_held && high_held
    }

    /// Whether every value it accepts meets `b`.
    fn implies(&self, b: &Bound) -> bool {
        match b {
            Bound::Int { low, high } => within(self.ints(), (*low, *high)),
            Bound::Float {
                low,
                high,
                high_inclusive,
            } => self.floats_within(*low, *high, *high_inclusive),
            Bound::Len { low, high } => within(self.lengths(), (*low, *high)),
            Bound::Matching {
                patterns,
                low,
                high,
            } => {
                let asked = |p: &String| {
                    (self.bounds.iter()).any(
                        |b| matches!(b, Bound::Matching { patterns, .. } if patterns.contains(p)),
                    )
                };
                within(self.lengths(), (*low, *high)) && patterns.iter().all(asked)
            }
            Bound::Text(_) => self.bounds.contains(b),
        }
    }

    /// Whether it or a part of it is refined.
    fn bounded(&self) -> bool {
        !self.bounds.is_empty() || self.args.iter().any(Shape::bounded)
    }

    /// Whether `new` accepts a value that this shape refuses, as far as the
    /// bounds say. Two uses of one refinement are left to its own row, which
    /// one of a dependency has not.
    fn loosened(&self, new: &Shape, names: &Names<'_>) -> bool {
        let (was, now) = (self.name.as_deref(), new.name.as_deref());
        if was.is_some_and(|n| now == Some(names.of(n)) && names.has_type(names.of(n))) {
            return false;
        }
        self.accepts_less(new, names)
    }

    /// [`Shape::loosened`], for the definitions of one refinement.
    fn accepts_less(&self, new: &Shape, names: &Names<'_>) -> bool {
        if names.of(&self.head) != new.head || self.args.len() != new.args.len() {
            return self.bounded();
        }
        self.bounds.iter().any(|b| !new.implies(b))
            || self
                .with(new, names)
                .iter()
                .any(|(o, n)| o.loosened(n, names))
    }

    /// Each argument with the one it became in `new`: by position, but for a
    /// union, whose members go by name, first those `new` has too.
    fn with<'s>(&'s self, new: &'s Shape, names: &Names<'_>) -> Vec<(&'s Shape, &'s Shape)> {
        if self.head != "union" {
            return self.args.iter().zip(&new.args).collect();
        }
        let same = |o: &Shape, n: &Shape| match (&o.name, &n.name) {
            (Some(a), Some(b)) => names.of(a) == b,
            (None, None) => names.of(&o.head) == n.head,
            _ => false,
        };
        let found = super::diff::parts(&self.args, &new.args, same, |_, _| true);
        found.same.into_iter().chain(found.changed).collect()
    }

    /// Whether `new` is the same type by its names.
    pub(super) fn names(&self, new: &Shape, names: &Names<'_>) -> bool {
        self.name.as_deref().map(|n| names.of(n)) == new.name.as_deref()
            && names.of(&self.head) == new.head
            && self.args.len() == new.args.len()
            && self.with(new, names).iter().all(|(o, n)| o.names(n, names))
    }

    /// What it accepts, as `lib.Pct in 0..=100`, and the same of `new`, for
    /// the innermost type that makes it accept less.
    fn told(&self, new: &Shape, names: &Names<'_>) -> (String, String) {
        let (mut old, mut new) = (self, new);
        while names.of(&old.head) == new.head
            && old.args.len() == new.args.len()
            && old.bounds.iter().all(|b| new.implies(b))
            && let Some((o, n)) =
                (old.with(new, names).into_iter()).find(|(o, n)| o.loosened(n, names))
        {
            (old, new) = (o, n);
        }
        (old.to_string(), new.to_string())
    }
}

impl std::fmt::Display for Shape {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name.as_deref().unwrap_or(&self.head))?;
        for b in &self.bounds {
            write!(f, " {b}")?;
        }
        Ok(())
    }
}

impl std::fmt::Display for Bound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        fn end<T: std::fmt::Debug>(t: &Option<T>) -> String {
            t.as_ref().map_or_else(String::new, |t| format!("{t:?}"))
        }
        match self {
            Bound::Int { low, high } => write!(f, "in {}..={}", end(low), end(high)),
            Bound::Float {
                low,
                high,
                high_inclusive,
            } => {
                let op = if *high_inclusive { "..=" } else { "..<" };
                write!(f, "in {}{op}{}", end(low), end(high))
            }
            Bound::Len { low, high } => write!(f, "len {}..={}", end(low), end(high)),
            Bound::Matching { patterns, .. } => write!(f, "matching {}", patterns.join(" and ")),
            Bound::Text(t) => write!(f, "= {t}"),
        }
    }
}

/// A refinement type that accepts a value it did not.
pub(super) fn types(pair: &Pair<'_>, out: &mut Vec<Change>) {
    for (old, new) in &pair.types {
        let (Some(was), Some(def), Some(new)) = (&old.shape, &old.def, new) else {
            continue;
        };
        let plain = Shape {
            head: new.key.clone(),
            ..Shape::default()
        };
        if was.accepts_less(new.shape.as_ref().unwrap_or(&plain), &pair.names) {
            let (before, after) = match &new.def {
                Some(now) => {
                    let (before, after) = told(def, now, &pair.names);
                    (before, Some(after))
                }
                None => (def.text.clone(), None),
            };
            out.push(Change {
                row: Row::Refinement,
                item: new.key.clone(),
                what: "refinement accepts more".to_string(),
                at: new.at.clone(),
                side: Side::New,
                before: Some(before),
                after,
                taken_by: None,
            });
        }
    }
}

/// A parameter, field or result whose type accepts a value it did not.
pub(super) fn parts(pair: &Pair<'_>, out: &mut Vec<Change>) {
    for (old, new) in &pair.funcs {
        let Some(new) = new else { continue };
        for (was, now) in matched(&old.params, &new.params) {
            part(pair, &new.key, "parameter", (was, now), out);
        }
        part(pair, &new.key, "", (&old.result, &new.result), out);
    }
    for (old, new) in &pair.types {
        let Some(new): &Option<&Type> = new else {
            continue;
        };
        for (was, now) in matched(&old.parts, &new.parts) {
            part(pair, &new.key, "field", (was, now), out);
        }
    }
}

fn part(
    pair: &Pair<'_>,
    item: &str,
    kind: &str,
    (old, new): (&Part, &Part),
    out: &mut Vec<Change>,
) {
    if old.shape.loosened(&new.shape, &pair.names) {
        let what = format!("{kind} {} accepts more", new.name);
        // The same words, so the type is another one than it was.
        let (before, after) = if old.text == new.text {
            let (before, after) = old.shape.told(&new.shape, &pair.names);
            (with(&old.text, &[before]), with(&new.text, &[after]))
        } else {
            (old.text.clone(), new.text.clone())
        };
        out.push(Change {
            row: Row::Refinement,
            item: item.to_string(),
            what: what.trim_start().to_string(),
            at: new.at.clone(),
            side: Side::New,
            before: Some(before),
            after: Some(after),
            taken_by: None,
        });
    }
}

/// Each old part with its new one: by name, then by position among those
/// left. One that goes is in no pair (OD-8).
fn matched<'a>(old: &'a [Part], new: &'a [Part]) -> Vec<(&'a Part, &'a Part)> {
    let in_both = |p: &&Part, of: &[Part]| of.iter().any(|q| q.name == p.name);
    let (named, gone): (Vec<&Part>, Vec<&Part>) = old.iter().partition(|p| in_both(p, new));
    let fresh = new.iter().filter(|p| !in_both(p, old));
    (named.into_iter())
        .filter_map(|o| Some((o, new.iter().find(|n| n.name == o.name)?)))
        .chain(gone.into_iter().zip(fresh))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn int(low: Option<i128>, high: Option<i128>) -> Shape {
        shape("Int", vec![Bound::Int { low, high }])
    }

    fn shape(head: &str, bounds: Vec<Bound>) -> Shape {
        Shape {
            head: head.to_string(),
            bounds,
            ..Shape::default()
        }
    }

    fn float(high: f64, high_inclusive: bool) -> Shape {
        let bound = Bound::Float {
            low: Some(0.0),
            high: Some(high),
            high_inclusive,
        };
        shape("Float", vec![bound])
    }

    fn more(old: &Shape, new: &Shape) -> bool {
        old.loosened(new, &Names::default())
    }

    #[test]
    fn a_range_accepts_more_when_an_end_moves_out() {
        let pct = int(Some(0), Some(100));
        assert!(!more(&pct, &pct));
        assert!(!more(&pct, &int(Some(1), Some(100))));
        assert!(more(&pct, &int(Some(-1), Some(100))));
        assert!(more(&pct, &int(Some(0), None)));
        assert!(more(&pct, &shape("Int", Vec::new())));
        assert!(!more(&shape("Int", Vec::new()), &pct));
    }

    /// Both levels of a refinement of a refinement count, and so does the
    /// range of the type below them.
    #[test]
    fn levels_meet() {
        let both = shape(
            "UInt8",
            vec![
                Bound::Int {
                    low: Some(10),
                    high: None,
                },
                Bound::Int {
                    low: None,
                    high: Some(20),
                },
            ],
        );
        let one = Bound::Int {
            low: Some(10),
            high: Some(20),
        };
        assert!(!more(&shape("UInt8", vec![one]), &both));
        let whole = Bound::Int {
            low: Some(0),
            high: Some(255),
        };
        assert!(!more(
            &shape("UInt8", vec![whole]),
            &shape("UInt8", Vec::new())
        ));
    }

    #[test]
    fn a_float_end_that_becomes_inclusive_accepts_more() {
        assert!(more(&float(1.0, false), &float(1.0, true)));
        assert!(!more(&float(1.0, true), &float(1.0, false)));
        assert!(!more(&float(1.0, false), &float(0.5, true)));
    }

    #[test]
    fn another_type_accepts_more_only_than_a_refined_one() {
        let list = |arg: Shape| Shape {
            args: vec![arg],
            ..shape("List", Vec::new())
        };
        let pct = int(Some(0), Some(100));
        assert!(more(&list(pct.clone()), &shape("Int", Vec::new())));
        assert!(more(&list(pct.clone()), &list(shape("Int", Vec::new()))));
        assert!(!more(&list(shape("Int", Vec::new())), &pct));
    }

    /// The row of the refinement's own type lists it once.
    #[test]
    fn two_uses_of_one_refinement_are_equal() {
        let used = |high| Shape {
            name: Some("app.Pct".to_string()),
            ..int(Some(0), Some(high))
        };
        let names = Names {
            types: ["app.Pct"].into(),
            ..Names::default()
        };
        assert!(!used(100).loosened(&used(200), &names));
        assert!(used(100).accepts_less(&used(200), &names));
        // One of a dependency has no row.
        assert!(more(&used(100), &used(200)));
    }

    #[test]
    fn a_bound_that_is_not_computed_compares_as_text() {
        let text = |t: &str| shape("Int", vec![Bound::Text(t.to_string())]);
        assert!(!more(&text("Int in f()..=9"), &text("Int in f()..=9")));
        assert!(more(&text("Int in f()..=9"), &text("Int in g()..=9")));
    }
}
