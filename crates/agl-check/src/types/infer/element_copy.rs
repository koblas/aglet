//! `format-element-copy-redundant` (spec section 14, "Layout and rewrites"):
//! an item taken out of a collection with `get`, changed, and put back,
//! where `update` (section 13) changes it in place. Design note 999,
//! section 4, holds the shape, the fixes and what is left alone.
//!
//! Runs over each block once the file is typed and judged, so a shape with
//! an error in it has that report alone. Whatever is not known to match is
//! left alone, and a fix not known to keep what the program does is a
//! review fix.

use super::Walk;
use super::capture::{holds_second_class, root_node, second_class};
use super::linear::path_names;
use super::unread::{bare, discarded, is_type};
use crate::syntax::Ast;
use crate::types::ty::{Def, Tri, Ty, has_unknown};
use agl_syntax::diag::{Edit, Related, Severity};
use agl_syntax::{Applicability, Diagnostic, Keyword, Punct, Span, SyntaxKind, WalkEvent};
use std::collections::HashMap;

/// The types a write copies whole when they have a second owner. A write to
/// a `SortedMap`, a `SortedSet` or a `Heap` copies one path.
const COPIED: [&str; 6] = ["List", "Map", "Set", "Deque", "Slots", "Lru"];

/// The types whose operations compare items with `cmp`.
const ORDERED: [&str; 3] = ["SortedMap", "SortedSet", "Heap"];

/// What a place starts from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Root {
    SelfValue,
    /// The local with this binding id.
    Local(usize),
}

/// A name or a field path that starts at a variable.
#[derive(PartialEq)]
struct Place {
    root: Root,
    fields: Vec<String>,
}

impl Place {
    /// Whether one of the two holds the other.
    fn meets(&self, other: &Place) -> bool {
        self.root == other.root && self.fields.iter().zip(&other.fields).all(|(a, b)| a == b)
    }

    /// Whether `self` is `other` or holds it.
    fn holds(&self, other: &Place) -> bool {
        self.fields.len() <= other.fields.len() && self.meets(other)
    }
}

/// `C.get(k)`.
struct Get {
    call: u32,
    owner: &'static str,
    /// The node of `C`.
    from: u32,
    place: Place,
    key: u32,
}

/// What follows the get when the key is missing.
#[derive(Clone, Copy)]
enum Miss {
    /// `.or(D)`: the node of `D`.
    Or(u32),
    /// `?`
    Try,
    /// `.ok_or(e)?`: the node of `e`.
    OkOr(u32),
    /// The block of a `guard let` or of a `None` arm.
    Leave(u32),
}

/// One get, change, put back.
struct Shape {
    get: Get,
    miss: Miss,
    /// The `VarStmt` of the copy.
    var: u32,
    changes: Vec<u32>,
    /// The call that puts it back.
    put: u32,
    span: Span,
}

/// What the changes of a shape do, when all of them fit it.
struct Changes {
    /// The type of the first collection written that is copied for it.
    copied: &'static str,
    /// Whether one of them may trap.
    trap: bool,
}

/// A shape that is reported.
struct Found<'w> {
    shape: Shape,
    changes: Changes,
    /// The method that puts the item back.
    put: &'w str,
    /// Whether the fix keeps what the program does.
    safe: bool,
}

/// Where each local is named and bound, read once a file has a shape.
struct Uses {
    /// By binding id: how often it is named, and the end of the last.
    named: HashMap<usize, (usize, u32)>,
    bound: HashMap<usize, u32>,
    /// The errors reported so far.
    errors: Vec<Span>,
}

impl Walk<'_, '_> {
    /// Reports each get, change, put back of the file, or for `agl query
    /// copies` notes the changes in each that would be reported.
    pub(super) fn element_copies(&mut self) {
        if !self.env.format && !self.env.copies {
            return;
        }
        let ast = self.ast;
        let len = u32::try_from(ast.tree().len()).unwrap_or(u32::MAX);
        let mut uses: Option<Uses> = None;
        let mut found: Vec<Found<'_>> = Vec::new();
        for block in (0..len).filter(|&n| ast.kind(n) == Some(SyntaxKind::Block)) {
            let stmts: Vec<u32> = ast.nodes(block).collect();
            for at in 0..stmts.len() {
                let Some(shape) = stmts.get(at..).and_then(|rest| self.shape(rest)) else {
                    continue;
                };
                let uses = uses.get_or_insert_with(|| self.uses());
                found.extend(self.judge_shape(shape, uses));
            }
        }
        let Some(uses) = uses else { return };
        if self.env.copies {
            let changes: Vec<Span> = (found.iter())
                .flat_map(|f| &f.shape.changes)
                .map(|&c| ast.span(c))
                .collect();
            self.facts.item_changes = changes;
            return;
        }
        self.keep_readers(&mut found, &uses);
        let mut starts: Vec<u32> = found.iter().map(|f| f.shape.span.start).collect();
        starts.sort_unstable();
        let mut reports: Vec<Diagnostic> = (found.iter())
            .map(|f| self.report_copy(f, &starts))
            .collect();
        self.out.append(&mut reports);
    }

    /// Makes a fix a review fix when the safe fixes of the file, together,
    /// take away the last read of a local or of a change to it, which is an
    /// error then.
    fn keep_readers(&self, found: &mut [Found<'_>], uses: &Uses) {
        let gone: HashMap<u32, usize> = (found.iter())
            .filter(|f| f.safe)
            .flat_map(|f| self.dropped_reads(f))
            .collect();
        if gone.is_empty() {
            return;
        }
        let mut left: HashMap<usize, usize> = HashMap::new();
        for id in gone.values() {
            let named = uses.named.get(id).map_or(0, |u| u.0);
            let left = left.entry(*id).or_insert(named);
            *left = left.saturating_sub(1);
        }
        let unread = self.unread_without(gone.keys().copied().collect());
        for f in found.iter_mut().filter(|f| f.safe) {
            f.safe = (self.dropped_reads(f).iter())
                .all(|(_, id)| left.get(id) != Some(&0) && !unread.contains(id));
        }
    }

    /// The names of locals that the fix of `f` reads no more: the fallback
    /// it drops, and the collection where only the `get` read it.
    ///
    /// The changes may read another field of the collection's variable. Those
    /// names go into the operands of the one call that is left, and what a
    /// change reads of its own variable is no read of it.
    fn dropped_reads(&self, f: &Found<'_>) -> Vec<(u32, usize)> {
        let ast = self.ast;
        let local = |n: u32| Some((n, *self.res.locals.get(&n)?));
        let dropped = match f.shape.miss {
            Miss::Or(d) if f.put == "replace" => local(bare(ast, d)),
            Miss::Leave(b) if ast.nodes(b).next().is_none() => None,
            _ => return Vec::new(),
        };
        let mut names: Vec<(u32, usize)> = dropped.into_iter().collect();
        if let Some((from, id)) = local(root_node(ast, f.shape.get.from)) {
            names.push((from, id));
            for &part in &f.shape.changes {
                let inside = ast.tree().preorder_from(part).filter_map(|ev| match ev {
                    WalkEvent::Enter(n) => local(n),
                    WalkEvent::Token(_) | WalkEvent::Leave(_) => None,
                });
                names.extend(inside.filter(|&(_, of)| of == id));
            }
        }
        names
    }

    fn uses(&self) -> Uses {
        let mut named: HashMap<usize, (usize, u32)> = HashMap::new();
        for (&n, &id) in &self.res.locals {
            let (count, last) = named.entry(id).or_default();
            *count += 1;
            *last = (*last).max(self.ast.span(n).end);
        }
        Uses {
            named,
            bound: self.res.binds.iter().map(|(&n, &id)| (id, n)).collect(),
            errors: (self.out.iter())
                .filter(|d| d.severity == Severity::Error && !agl_syntax::codes::is_format(d.code))
                .map(|d| d.span)
                .collect(),
        }
    }

    /// The shape that starts at the first of `stmts`: its statements in
    /// their order, with what is read and changed still to judge.
    fn shape(&self, stmts: &[u32]) -> Option<Shape> {
        let ast = self.ast;
        let (&first, rest) = stmts.split_first()?;
        let start = ast.span(first).start;
        let shape = |get, miss, var, rest: &[u32], end: Option<u32>| {
            let (changes, put, put_end) = self.changes_to_put(rest)?;
            let end = end.unwrap_or(put_end);
            Some(Shape {
                get,
                miss,
                var,
                changes,
                put,
                span: Span { start, end },
            })
        };
        match ast.kind(first)? {
            SyntaxKind::VarStmt => {
                let (get, miss) = self.get_or(var_value(ast, first)?)?;
                shape(get, miss, first, rest, None)
            }
            SyntaxKind::GuardStmt => {
                let mut kids = ast.nodes(first);
                let (item, value) = (self.some_name(kids.next()?)?, kids.next()?);
                let get = self.get_call(value)?;
                let (&var, rest) = rest.split_first()?;
                self.copies_name(var, item)?;
                let leave = Miss::Leave(ast.node_of(first, SyntaxKind::Block)?);
                shape(get, leave, var, rest, None)
            }
            SyntaxKind::ExprStmt => {
                let m = ast.node_of(first, SyntaxKind::MatchExpr)?;
                let mut kids = ast.nodes(m);
                let get = self.get_call(kids.next()?)?;
                let (a, b) = (arm(ast, kids.next()?)?, arm(ast, kids.next()?)?);
                if kids.next().is_some() {
                    return None;
                }
                let (none, some) = if is_none(ast, a.0) { (a, b) } else { (b, a) };
                if !is_none(ast, none.0) {
                    return None;
                }
                let item = self.some_name(some.0)?;
                let inner: Vec<u32> = ast.nodes(some.1).collect();
                let (&var, rest) = inner.split_first()?;
                self.copies_name(var, item)?;
                let found = shape(
                    get,
                    Miss::Leave(none.1),
                    var,
                    rest,
                    Some(ast.span(first).end),
                )?;
                // The arm holds the shape and nothing else.
                (found.changes.len() + 1 == rest.len()).then_some(found)
            }
            _ => None,
        }
    }

    /// The changes at the start of `stmts` with the call after them, which
    /// may be the put, and the end of its statement.
    fn changes_to_put(&self, stmts: &[u32]) -> Option<(Vec<u32>, u32, u32)> {
        let ast = self.ast;
        let mut changes = Vec::new();
        for &s in stmts {
            if let Some(call) = called(ast, s)
                && let Some((_, name)) = self.std_method(call)
                && matches!(name, "insert" | "replace")
                && self.args(call, true).is_some_and(|a| a.len() == 2)
                && !changes.is_empty()
                && self.copy_put(call, &changes)
            {
                return Some((changes, call, ast.span(s).end));
            }
            if !matches!(
                ast.kind(s),
                Some(SyntaxKind::ExprStmt | SyntaxKind::LetStmt | SyntaxKind::AssignStmt)
            ) {
                return None;
            }
            changes.push(s);
        }
        None
    }

    /// Whether `call` puts the variable that `changes` change into another
    /// place.
    fn copy_put(&self, call: u32, changes: &[u32]) -> bool {
        let ast = self.ast;
        let changed = (changes.first())
            .and_then(|&c| self.changed_place(c))
            .and_then(|p| self.place(p));
        let put = (self.args(call, true))
            .and_then(|a| a.last().copied())
            .filter(|&v| ast.kind(bare(ast, v)) == Some(SyntaxKind::NameExpr))
            .and_then(|v| self.place(v));
        let to = self.receiver(call).and_then(|r| self.place(r));
        match (changed, put, to) {
            (Some(c), Some(p), Some(to)) => c.root == p.root && to.root != p.root,
            _ => false,
        }
    }

    /// The place that change statement `s` writes, as it is written.
    fn changed_place(&self, s: u32) -> Option<u32> {
        match self.ast.kind(s)? {
            SyntaxKind::AssignStmt => self.ast.nodes(s).next(),
            _ => self.receiver(called(self.ast, s)?),
        }
    }

    /// The name that pattern `p`, `Some(x)`, binds.
    fn some_name(&self, p: u32) -> Option<usize> {
        let ast = self.ast;
        if ast.kind(p) != Some(SyntaxKind::CtorPat) || ast.text(ast.upper(p)?) != "Some" {
            return None;
        }
        let mut subs = ast.nodes(ast.node_of(p, SyntaxKind::SubPatList)?);
        let x = subs.next()?;
        if subs.next().is_some() || ast.kind(x) != Some(SyntaxKind::BindPat) {
            return None;
        }
        self.res.binds.get(&x).copied()
    }

    /// `Some(())` when statement `s` is `var s = x`, `x` being local `item`.
    fn copies_name(&self, s: u32, item: usize) -> Option<()> {
        let ast = self.ast;
        if ast.kind(s) != Some(SyntaxKind::VarStmt) {
            return None;
        }
        let v = bare(ast, var_value(ast, s)?);
        (self.res.locals.get(&v) == Some(&item)).then_some(())
    }

    /// `C.get(k)` with `.or(D)`, `?` or `.ok_or(e)?` after it.
    fn get_or(&self, v: u32) -> Option<(Get, Miss)> {
        let ast = self.ast;
        let v = bare(ast, v);
        let on_option = |call: u32, name: &str| {
            let given = self.std_method(call) == Some(("Option", name));
            let arg = self.args(call, true).filter(|_| given)?;
            let [arg] = arg.as_slice() else { return None };
            Some((self.get_call(self.receiver(call)?)?, *arg))
        };
        match ast.kind(v)? {
            SyntaxKind::CallExpr => {
                let (get, d) = on_option(v, "or")?;
                Some((get, Miss::Or(d)))
            }
            SyntaxKind::TryExpr => {
                let inner = bare(ast, ast.nodes(v).next()?);
                if let Some(get) = self.get_call(inner) {
                    return Some((get, Miss::Try));
                }
                let (get, e) = on_option(inner, "ok_or")?;
                Some((get, Miss::OkOr(e)))
            }
            _ => None,
        }
    }

    /// `C.get(k)`, where `C` is a place of a type with `update` and `k` is
    /// one name, literal or field path.
    fn get_call(&self, call: u32) -> Option<Get> {
        let ast = self.ast;
        let call = bare(ast, call);
        let (owner, name) = self.std_method(call)?;
        if name != "get" || !matches!(owner, "List" | "Map" | "SortedMap" | "Lru" | "Slots") {
            return None;
        }
        let args = self.args(call, true)?;
        let [key] = args.as_slice() else { return None };
        if !self.is_simple(*key) {
            return None;
        }
        let from = bare(ast, self.receiver(call)?);
        Some(Get {
            call,
            owner,
            from,
            place: self.place(from)?,
            key: *key,
        })
    }

    /// The std type and name of the method that call `call` calls.
    fn std_method(&self, call: u32) -> Option<(&'static str, &str)> {
        if self.ast.kind(call) != Some(SyntaxKind::CallExpr) {
            return None;
        }
        let fact = self.facts.std.get(&self.ast.nodes(call).next()?)?;
        fact.method.then_some((fact.owner, fact.name.as_str()))
    }

    /// What method call `call` is made on.
    fn receiver(&self, call: u32) -> Option<u32> {
        let callee = self.ast.nodes(call).next()?;
        self.ast.nodes(callee).next()
    }

    /// The values of call `call`'s arguments, none of them `mut`, `take` or
    /// the base of an update, and none with a label when `plain`.
    fn args(&self, call: u32, plain: bool) -> Option<Vec<u32>> {
        let ast = self.ast;
        let list = ast.node_of(call, SyntaxKind::ArgList)?;
        ast.nodes(list)
            .map(|a| {
                let fits = ast.kind(a) == Some(SyntaxKind::Arg)
                    && !ast.has_keyword(a, Keyword::Mut)
                    && !ast.has_keyword(a, Keyword::Take)
                    && !(plain && ast.lower(a).is_some());
                ast.nodes(a).last().filter(|_| fits)
            })
            .collect()
    }

    /// The place expression `e` names, when it starts at a variable.
    fn place(&self, e: u32) -> Option<Place> {
        let (root, fields) = path_names(self.ast, e)?;
        let root = if self.ast.has_keyword(root, Keyword::SelfValue) {
            Root::SelfValue
        } else {
            Root::Local(*self.res.locals.get(&root)?)
        };
        Some(Place { root, fields })
    }

    /// Whether `e` is one name, literal or field path, or an empty list: it
    /// runs nothing. A negative number is one literal.
    fn is_simple(&self, e: u32) -> bool {
        let ast = self.ast;
        let e = bare(ast, e);
        match ast.kind(e) {
            Some(SyntaxKind::PrefixExpr) => {
                self.punct(e) == Some(Punct::Minus)
                    && (ast.nodes(e).next())
                        .is_some_and(|n| ast.kind(bare(ast, n)) == Some(SyntaxKind::Literal))
            }
            Some(SyntaxKind::Literal | SyntaxKind::NameExpr | SyntaxKind::UnitExpr) => true,
            Some(SyntaxKind::StringLit | SyntaxKind::ListExpr) => ast.nodes(e).next().is_none(),
            Some(SyntaxKind::FieldExpr) => path_names(ast, e).is_some(),
            _ => false,
        }
    }

    /// Whether `d` is a name, a literal or an empty collection.
    fn is_fallback(&self, d: u32) -> bool {
        let ast = self.ast;
        let d = bare(ast, d);
        match ast.kind(d) {
            Some(SyntaxKind::FieldExpr) => false,
            Some(SyntaxKind::CallExpr) => {
                let made = (ast.nodes(d).next())
                    .and_then(|c| self.facts.std.get(&c))
                    .filter(|f| !f.method);
                let args = self.args(d, true);
                match (made.map(|f| f.name.as_str()), args.as_deref()) {
                    (Some("empty"), Some([])) => true,
                    (Some("from"), Some([xs])) => {
                        let xs = bare(ast, *xs);
                        ast.kind(xs) == Some(SyntaxKind::ListExpr) && ast.nodes(xs).next().is_none()
                    }
                    _ => false,
                }
            }
            _ => self.is_simple(d),
        }
    }

    /// `shape`, when all of it fits.
    fn judge_shape(&self, shape: Shape, uses: &Uses) -> Option<Found<'_>> {
        let ast = self.ast;
        let get = &shape.get;
        let copy = *self.res.binds.get(&shape.var)?;
        let faulty = |e: &Span| e.start < shape.span.end && shape.span.start < e.end;
        if uses.errors.iter().any(faulty)
            || uses.named.get(&copy).is_none_or(|u| u.1 > shape.span.end)
        {
            return None;
        }
        // `x` of `Some(x)` is read by `var s = x` alone.
        if matches!(shape.miss, Miss::Leave(_)) {
            let x = self
                .res
                .locals
                .get(&bare(ast, var_value(ast, shape.var)?))?;
            if uses.named.get(x).is_none_or(|u| u.0 != 1) {
                return None;
            }
        }
        let Ty::Named(Def::Prelude("Option"), item) = self.type_at(get.call)? else {
            return None;
        };
        let item = item.first()?;
        let copied = self.tab.settle(self.bindings.get(&copy)?);
        if copied != *item || has_unknown(item, 0) {
            return None;
        }
        let put = self.puts_back(&shape, copy)?;
        let changes = self.judge_changes(&shape, copy)?;
        let judged = self.has_invariant(get.from)?;
        match shape.miss {
            Miss::Or(d) => {
                let own = self.place(d).is_some_and(|p| p.root == get.place.root);
                if !self.is_fallback(d) || own || (put == "insert" && judged) {
                    return None;
                }
            }
            Miss::OkOr(e) => {
                self.moved(e, &get.place, None)?;
            }
            Miss::Try | Miss::Leave(_) => {}
        }
        let safe = self.keeps_meaning(&shape, &changes, judged, put, uses)
            && self.env.is_data(item) == Tri::Yes;
        Some(Found {
            shape,
            changes,
            put,
            safe,
        })
    }

    /// The name of the method that puts `copy` back where the get took it
    /// from, called as the statement that drops its result.
    fn puts_back(&self, shape: &Shape, copy: usize) -> Option<&str> {
        let ast = self.ast;
        let get = &shape.get;
        let (owner, name) = self.std_method(shape.put)?;
        let args = self.args(shape.put, true)?;
        let [key, value] = args.as_slice() else {
            return None;
        };
        let text = |n: u32| ast.one_line(ast.span(bare(ast, n)));
        let same_key = text(*key) == text(get.key)
            && self.place(*key).map(|p| p.root) == self.place(get.key).map(|p| p.root);
        let fits = owner == get.owner
            && self.place(self.receiver(shape.put)?)? == get.place
            && same_key
            && self.res.locals.get(&bare(ast, *value)) == Some(&copy);
        let named = match owner {
            "List" | "Slots" => name == "replace",
            _ => name == "insert",
        };
        (fits && named).then_some(name)
    }

    /// What the changes of `shape` do; `None` when one of them is no change
    /// to local `copy` alone, or none writes a collection the copy shares.
    fn judge_changes(&self, shape: &Shape, copy: usize) -> Option<Changes> {
        let ast = self.ast;
        let mut assigned: Vec<Place> = Vec::new();
        let mut copied: Option<&'static str> = None;
        let mut trap = false;
        for &s in &shape.changes {
            let written = self.changed_place(s)?;
            let place = self.place(written)?;
            if place.root != Root::Local(copy) {
                return None;
            }
            trap |= self.has_invariant(written)?;
            if ast.kind(s) == Some(SyntaxKind::AssignStmt) {
                let value = ast.nodes(s).nth(1)?;
                if place.fields.is_empty() {
                    return None;
                }
                trap |= !self.moved(value, &shape.get.place, Some(copy))?;
                assigned.push(place);
                continue;
            }
            let call = called(ast, s)?;
            let (owner, _) = self.std_method(call)?;
            if !(self.facts.mut_receivers).contains(&ast.nodes(call).next()?) {
                return None;
            }
            for a in self.args(call, false)? {
                trap |= !self.moved(a, &shape.get.place, Some(copy))?;
                // The library calls a function it is given.
                trap |= matches!(self.type_at(a)?, Ty::Fn(..));
            }
            trap |= self.compares(owner, written);
            if copied.is_none()
                && COPIED.contains(&owner)
                && !assigned.iter().any(|a| a.holds(&place))
            {
                copied = Some(owner);
            }
        }
        Some(Changes {
            copied: copied?,
            trap,
        })
    }

    /// Whether a record on the path from place `at` to its root, both
    /// included, has an invariant. `None` when a type is not known.
    fn has_invariant(&self, at: u32) -> Option<bool> {
        let mut at = bare(self.ast, at);
        loop {
            let t = self.tab.settle(self.lin.place_tys.get(&at)?);
            if has_unknown(&t, 0) {
                return None;
            }
            if self.env.invariant(&t).is_some() {
                return Some(true);
            }
            if self.ast.kind(at) != Some(SyntaxKind::FieldExpr) {
                return Some(false);
            }
            at = bare(self.ast, self.ast.nodes(at).next()?);
        }
    }

    /// Whether an operation on `at`, a collection of std type `owner`, may
    /// run a package's `cmp`.
    fn compares(&self, owner: &str, at: u32) -> bool {
        if !ORDERED.contains(&owner) {
            return false;
        }
        let at = self.lin.place_tys.get(&bare(self.ast, at));
        let Some(Ty::Named(_, args)) = at.map(|t| self.tab.settle(t)) else {
            return true;
        };
        let mut work: Vec<Ty> = args.into_iter().take(1).collect();
        while let Some(t) = work.pop() {
            match t {
                Ty::Prim(_) | Ty::Unit | Ty::Never => {}
                Ty::Named(Def::Prelude(_) | Def::Std(..), args) | Ty::Tuple(args) => {
                    work.extend(args);
                }
                _ => return true,
            }
        }
        false
    }

    /// Whether value `e`, which the fix evaluates at another time, runs
    /// nothing that may trap. `None` when it may not move: it does more than
    /// read, reads `from`, or, in the changes to local `copy`, reads what a
    /// function literal may not capture.
    fn moved(&self, e: u32, from: &Place, copy: Option<usize>) -> Option<bool> {
        let ast = self.ast;
        let mut work = vec![e];
        while let Some(n) = work.pop() {
            let kind = ast.kind(n)?;
            match kind {
                SyntaxKind::Literal
                | SyntaxKind::UnitExpr
                | SyntaxKind::StringLit
                | SyntaxKind::Interp
                | SyntaxKind::ParenExpr
                | SyntaxKind::TupleExpr
                | SyntaxKind::ListExpr
                | SyntaxKind::BinExpr
                | SyntaxKind::PrefixExpr
                | SyntaxKind::ArgList
                | SyntaxKind::ArgRest
                | SyntaxKind::Arg => work.extend(ast.nodes(n).filter(|&k| !is_type(ast, k))),
                SyntaxKind::NameExpr | SyntaxKind::FieldExpr => {
                    if let Some(p) = self.place(n) {
                        if p.meets(from) || !(copy.is_none() || self.may_capture(n)) {
                            return None;
                        }
                    } else if path_names(ast, n).is_none() {
                        work.push(ast.nodes(n).next()?);
                    }
                }
                SyntaxKind::CallExpr => {
                    let callee = ast.nodes(n).next()?;
                    let plain = self.pure_call(n) || self.facts.conversions.contains_key(&callee);
                    if !plain
                        || !self.changed_places(n).is_empty()
                        || self.lin.never_calls.contains(&n)
                    {
                        return None;
                    }
                    // A method reads all of what it is called on.
                    work.push(match ast.kind(callee)? {
                        SyntaxKind::FieldExpr => ast.nodes(callee).next()?,
                        _ => callee,
                    });
                    work.push(ast.node_of(n, SyntaxKind::ArgList)?);
                }
                _ => return None,
            }
        }
        Some(self.is_simple(e))
    }

    /// Whether a function literal may capture the value of place `n`.
    pub(super) fn may_capture(&self, n: u32) -> bool {
        let t = (self.lin.place_tys.get(&n))
            .map(|t| self.tab.settle(t))
            .or_else(|| self.type_at(n));
        t.is_some_and(|t| {
            !has_unknown(&t, 0)
                && !second_class(&t)
                && !holds_second_class(&t, 0)
                && !self.holds_or_may(&t, true)
        })
    }

    /// Whether the fix keeps what the program does, traps included, for an
    /// item that is `Data`. `judged` says that a record on the collection's
    /// path has an invariant. [`Self::keep_readers`] judges the locals.
    fn keeps_meaning(
        &self,
        shape: &Shape,
        changes: &Changes,
        judged: bool,
        put: &str,
        uses: &Uses,
    ) -> bool {
        let ast = self.ast;
        let get = &shape.get;
        let trap = changes.trap || self.compares(get.owner, get.from);
        // `e` is evaluated before the changes today, and after them then.
        let late = matches!(shape.miss, Miss::OkOr(e) if !self.is_simple(e));
        // Nothing sees a `var` of the function once it traps.
        let local = matches!(get.place.root, Root::Local(id)
            if uses.bound.get(&id).is_some_and(|&b| ast.kind(b) == Some(SyntaxKind::VarStmt)));
        if !local && (trap || late) || late && (trap || judged) {
            return false;
        }
        // A type written on the copy may be the one use of an import.
        let qualified = |n: u32| ast.one_line(ast.span(n)).contains('.');
        let annotated = ast
            .nodes(shape.var)
            .any(|k| is_type(ast, k) && qualified(k));
        let dropped = match shape.miss {
            // A miss runs no change then, and `D` is gone.
            Miss::Or(d) if put == "replace" => {
                let d = bare(ast, d);
                let kept = match ast.kind(d) {
                    Some(SyntaxKind::NameExpr) => self.res.locals.contains_key(&d),
                    Some(SyntaxKind::CallExpr) => (ast.nodes(d).next())
                        .and_then(|c| self.facts.std.get(&c))
                        .is_some_and(|f| matches!(f.owner, "Map" | "Set")),
                    _ => true,
                };
                trap || !kept
            }
            _ => false,
        };
        !annotated && !dropped
    }

    /// The report on `f`. `starts` holds where each reported shape of the
    /// file starts, sorted.
    fn report_copy(&self, f: &Found<'_>, starts: &[u32]) -> Diagnostic {
        let ast = self.ast;
        let shape = &f.shape;
        let get = &shape.get;
        let from = ast.one_line(ast.span(get.from));
        let mut d = Diagnostic::error(
            "format-element-copy-redundant",
            ast.span(get.call),
            format!(
                "this item is changed and put back, which copies a whole `{}` each time: `{from}.update` changes it in place",
                f.changes.copied
            ),
        );
        d.related.push(Related {
            span: ast.span(shape.put),
            message: "the item is put back here".to_string(),
        });
        // Tested first: `in_place` reads all of the shape, which would cost
        // the square of a deep nest.
        let holds_another = matches!(shape.miss, Miss::Leave(b) if {
            let b = ast.span(b);
            let at = starts.partition_point(|&s| s < b.start);
            starts.get(at).is_some_and(|&s| s < b.end)
        });
        if holds_another {
            return d;
        }
        let Some(replace) = self.in_place(shape, f.put) else {
            return d;
        };
        let how = if f.safe {
            Applicability::Safe
        } else {
            Applicability::Review
        };
        let edit = Edit {
            span: shape.span,
            replace,
        };
        d.with_fix(
            format!("change the item with `{from}.update`"),
            how,
            vec![edit],
        )
    }

    /// The statements that take the place of `shape`, laid out as the
    /// formatter does. `None` when that would delete a comment, or when a
    /// doc example would get a line without its `///`.
    fn in_place(&self, shape: &Shape, put: &str) -> Option<String> {
        let ast = self.ast;
        let get = &shape.get;
        let text = |n: u32| {
            let s = ast.span(n);
            ast.src.get(s.start as usize..s.end as usize)
        };
        if ast.has_comment(shape.span) {
            return None;
        }
        let (from, key) = (text(get.from)?, text(get.key)?);
        let copy = ast.text(ast.lower(shape.var)?);
        let body: Option<Vec<&str>> = shape.changes.iter().map(|&s| text(s)).collect();
        let body = body?.join("\n");
        let update = format!("{from}.update({key}, fn(mut {copy}) {{\n{body}\n}})");
        let written = match shape.miss {
            Miss::Or(d) if put == "insert" => {
                let drop = if get.owner == "Lru" { "let _ = " } else { "" };
                format!(
                    "if !{from}.has({key}) {{\n{drop}{from}.insert({key}, {})\n}}\nlet _ = {update}",
                    text(d)?
                )
            }
            Miss::Try => format!("{update}?"),
            Miss::OkOr(e) => format!("{update}.ok_or({})?", text(e)?),
            Miss::Leave(b) if ast.nodes(b).next().is_some() => {
                format!("if {update}.is_none() {}", text(b)?)
            }
            Miss::Or(_) | Miss::Leave(_) => format!("let _ = {update}"),
        };
        let labels = match shape.miss {
            Miss::Leave(b) => {
                // Of the two forms with a block for the miss, a `match` goes
                // away, and a `guard` was not in a jump's way.
                let was_match = ast
                    .src
                    .get(shape.span.start as usize..)?
                    .starts_with("match");
                self.labels_left_to(b, was_match)?
            }
            _ => Vec::new(),
        };
        let written = laid_out(&written, self.depth_of(shape.span.start), &labels)?;
        let example = (self.env.units.get(self.unit)).is_none_or(|u| u.synthetic.is_some());
        (!example || !written.contains('\n')).then_some(written)
    }

    /// The labels outside block `b` that its jumps name, each once. `None` when
    /// the block comes out of a `match` and a jump names its nearest loop:
    /// that name may be there only to leave through the `match`, and a name
    /// no jump needs is an error.
    fn labels_left_to(&self, b: u32, was_match: bool) -> Option<Vec<&str>> {
        let ast = self.ast;
        let start = ast.span(b).start;
        let mut labels = Vec::new();
        let mut todo = vec![b];
        while let Some(n) = todo.pop() {
            let target = ast.parsed.loops.target(n);
            // A loop that holds the jump and starts in the block is in it.
            let own = target.is_some_and(|t| ast.span(t.node).start >= start);
            if let (Some(SyntaxKind::BreakStmt | SyntaxKind::ContinueStmt), Some(name)) =
                (ast.kind(n), ast.lower(n))
                && !own
            {
                if was_match && target.is_none_or(|t| t.outer == 0) {
                    return None;
                }
                labels.push(ast.text(name));
            }
            todo.extend(ast.nodes(n));
        }
        labels.sort_unstable();
        labels.dedup();
        Some(labels)
    }

    /// How many blocks deep the line of offset `at` is indented.
    fn depth_of(&self, at: u32) -> usize {
        let before = self.ast.src.get(..at as usize).unwrap_or_default();
        let line = before.rsplit('\n').next().unwrap_or_default();
        (line.chars().take_while(|c| *c == ' ').count() / 2).max(1)
    }
}

/// `stmts` as the formatter lays them out `depth` blocks deep, without the
/// first line's indent. `labels` are the loops outside them that they jump
/// to. `None` when they do not parse there.
fn laid_out(stmts: &str, depth: usize, labels: &[&str]) -> Option<String> {
    const FIRST: &str = "let a = 1";
    let loops = depth.checked_sub(1)?;
    let mut open: String = labels.iter().map(|l| format!("{l}: for {{\n")).collect();
    open.push_str(&"for {\n".repeat(loops.checked_sub(labels.len())?));
    let close = "}\n".repeat(depth);
    let src = format!("module m\n\nfn f() {{\n{open}{FIRST}\n{stmts}\n{close}");
    let out = agl_syntax::fmt::format(&src).ok()?;
    let mut lines: Vec<&str> = out.lines().collect();
    let at = lines.iter().position(|l| l.trim() == FIRST)?;
    lines.truncate(lines.len().checked_sub(depth)?);
    let text = lines.get(at + 1..)?.join("\n");
    let text = text.trim_start();
    (!text.is_empty()).then(|| text.to_string())
}

/// The value of `var` statement `s`.
fn var_value(ast: Ast<'_>, s: u32) -> Option<u32> {
    ast.nodes(s).last().filter(|&v| !is_type(ast, v))
}

/// The call that statement `s` makes, alone or as `let _ = call`.
fn called(ast: Ast<'_>, s: u32) -> Option<u32> {
    let e = match ast.kind(s)? {
        SyntaxKind::ExprStmt => ast.nodes(s).next()?,
        SyntaxKind::LetStmt => discarded(ast, s)?,
        _ => return None,
    };
    (ast.kind(e) == Some(SyntaxKind::CallExpr)).then_some(e)
}

/// The pattern and the block of match arm `a`, which has no guard.
fn arm(ast: Ast<'_>, a: u32) -> Option<(u32, u32)> {
    let mut kids = ast.nodes(a);
    let (pattern, body) = (kids.next()?, kids.next()?);
    let fits = ast.kind(a) == Some(SyntaxKind::MatchArm)
        && ast.kind(body) == Some(SyntaxKind::Block)
        && kids.next().is_none();
    fits.then_some((pattern, body))
}

fn is_none(ast: Ast<'_>, p: u32) -> bool {
    ast.kind(p) == Some(SyntaxKind::CtorPat)
        && ast.upper(p).is_some_and(|t| ast.text(t) == "None")
        && ast.nodes(p).next().is_none()
}
