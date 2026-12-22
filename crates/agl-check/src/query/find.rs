//! `agl query find` (DOC-SPEC 14 "Finding things with `agl query`",
//! design 632): the shape grammar, and matching rules 1 to 5 against the
//! checker's own signatures.
//!
//! A shape is lowered by the checker itself: [`file_text`] writes it as a
//! function header in a file of the root module that imports every std,
//! package and dependency module, and [`classify`] reads that function's
//! signature back once the type pass has run.

use super::EntryId;
use crate::PackageSource;
use crate::modules::{FileKind, module_path};
use crate::std_lib;
use crate::syntax::Ast;
use crate::types::{Env, ParamId, Sig, Tri, Ty, result_type};
use agl_syntax::{Punct, SourceFile, SyntaxKind, TokenKind, lex, parse_file};
use std::collections::{BTreeMap, HashSet};

/// The function the shape file declares for a shape with a result.
const SHAPE_FN: &str = "agl_query_shape";
/// The function the shape file declares for a shape whose result is `...`.
const ANY_FN: &str = "agl_query_any";

/// The most types a shape or a candidate may have for a match to be
/// searched; the multiset search is factorial in it.
const MAX_PARAMS: usize = 12;
/// The unification steps one match may take.
const MAX_STEPS: usize = 20_000;
/// How deep unification follows a type.
const MAX_TY_DEPTH: usize = 32;
/// The longest shape text: each top-level `->` is tried as the split,
/// and each try parses the whole shape.
const MAX_SHAPE_BYTES: usize = 512;
/// The most top-level `->` a shape may have.
const MAX_ARROWS: usize = 16;

/// How a candidate fits the shape: exact, or one of rule 5's tiers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub entry: EntryId,
    /// 0 for an exact match; 1 to 3 for rule 5's tiers.
    pub tier: u8,
    /// What differs, for a tier above 0.
    pub note: Option<String>,
}

/// A `find` shape, split into its written parts.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Shape {
    params: Vec<String>,
    /// `None` for `...`.
    result: Option<String>,
    /// Its single-capital names, each a type parameter.
    letters: Vec<String>,
}

impl Shape {
    /// Splits `text` at the leftmost top-level `->` whose sides both
    /// parse; why it is not a shape otherwise.
    pub(crate) fn parse(text: &str) -> Result<Shape, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("empty shape; write `[types] -> result`".to_string());
        }
        let dots = text.matches("...").count();
        let any_result = text
            .strip_suffix("...")
            .is_some_and(|rest| rest.trim_end().ends_with("->"));
        if dots > 1 || (dots == 1 && !any_result) {
            return Err(format!(
                "shape `{text}`: `...` stands only for the whole result"
            ));
        }
        if text.len() > MAX_SHAPE_BYTES {
            return Err(format!(
                "shape is {} bytes; a shape has at most {MAX_SHAPE_BYTES}",
                text.len()
            ));
        }
        let arrows = top_level(text, Punct::Arrow);
        if arrows.is_empty() {
            return Err(format!(
                "shape `{text}` has no `->`; write `[types] -> result`"
            ));
        }
        if arrows.len() > MAX_ARROWS {
            return Err(format!(
                "shape `{text}` has {} top-level `->`; a shape has at most {MAX_ARROWS}",
                arrows.len()
            ));
        }
        let letters = letters(text);
        for at in arrows {
            let (Some(left), Some(right)) = (text.get(..at), text.get(at + 2..)) else {
                continue;
            };
            let right = right.trim();
            let shape = Shape {
                params: split_params(left),
                result: (right != "...").then(|| right.to_string()),
                letters: letters.clone(),
            };
            if shape.params.len() <= MAX_PARAMS && shape.parses() {
                return Ok(shape);
            }
        }
        Err(format!(
            "shape `{text}` does not parse; write `[types] -> result`"
        ))
    }

    /// Each `q.Name` the shape writes, with a one-segment qualifier `q`.
    fn qualified_names(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for part in self.params.iter().chain(self.result.as_ref()) {
            let tokens = lex(part).tokens;
            let text = |t: &agl_syntax::Token| {
                part.get(t.span.start as usize..t.span.end as usize)
                    .unwrap_or_default()
                    .to_string()
            };
            for (i, w) in tokens.windows(3).enumerate() {
                let [q, dot, name] = w else {
                    continue;
                };
                let after_dot = i
                    .checked_sub(1)
                    .and_then(|j| tokens.get(j))
                    .is_some_and(|t| t.kind == TokenKind::Punct(Punct::Dot));
                if q.kind == TokenKind::Lower
                    && dot.kind == TokenKind::Punct(Punct::Dot)
                    && name.kind == TokenKind::Upper
                    && !after_dot
                {
                    out.push((text(q), text(name)));
                }
            }
        }
        out
    }

    /// Writes each bare type name `qualifier` gives a qualifier for as
    /// `qualifier.Name`: a package type outside the root module, named
    /// unqualified (QY-2). An error when `qualifier` gives one.
    pub(crate) fn qualify(
        &mut self,
        qualifier: &dyn Fn(&str) -> Result<Option<String>, String>,
    ) -> Result<(), String> {
        let parts = self.params.iter_mut().chain(self.result.as_mut());
        for part in parts {
            let tokens = lex(part).tokens;
            let mut out = String::new();
            let mut from = 0usize;
            for (i, t) in tokens.iter().enumerate() {
                let (start, end) = (t.span.start as usize, t.span.end as usize);
                let dot = |j: Option<usize>| {
                    j.and_then(|j| tokens.get(j))
                        .is_some_and(|n| n.kind == TokenKind::Punct(Punct::Dot))
                };
                if t.kind != TokenKind::Upper || dot(i.checked_sub(1)) || dot(Some(i + 1)) {
                    continue;
                }
                let name = part.get(start..end).unwrap_or_default();
                if let Some(q) = qualifier(name)? {
                    out.push_str(part.get(from..start).unwrap_or_default());
                    out.push_str(&format!("{q}.{name}"));
                    from = end;
                }
            }
            if from > 0 {
                out.push_str(part.get(from..).unwrap_or_default());
                *part = out;
            }
        }
        Ok(())
    }

    /// The function header that carries the shape.
    fn header(&self) -> String {
        let tparams = if self.letters.is_empty() {
            String::new()
        } else {
            format!("<{}>", self.letters.join(", "))
        };
        let params: Vec<String> = self
            .params
            .iter()
            .enumerate()
            .map(|(i, p)| format!("p{i}: {p}"))
            .collect();
        let (name, result) = match &self.result {
            Some(r) => (SHAPE_FN, r.as_str()),
            None => (ANY_FN, "()"),
        };
        format!("fn {name}{tparams}({}) -> {result} {{}}", params.join(", "))
    }

    fn parses(&self) -> bool {
        let src = format!("module q\n\n{}\n", self.header());
        parse_file(&src).diagnostics.is_empty()
    }
}

/// The byte offsets of each `want` outside `<>`, `()` and `[]` in `text`.
fn top_level(text: &str, want: Punct) -> Vec<usize> {
    let mut depth = 0usize;
    let mut out = Vec::new();
    for t in lex(text).tokens {
        match t.kind {
            TokenKind::Punct(Punct::Lt | Punct::LParen | Punct::LBracket) => depth += 1,
            TokenKind::Punct(Punct::Gt | Punct::RParen | Punct::RBracket) => {
                depth = depth.saturating_sub(1);
            }
            TokenKind::Punct(p) if p == want && depth == 0 => out.push(t.span.start as usize),
            _ => {}
        }
    }
    out
}

/// The types before a shape's `->`, split on top-level commas.
fn split_params(left: &str) -> Vec<String> {
    if left.trim().is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut from = 0;
    for at in top_level(left, Punct::Comma) {
        out.push(left.get(from..at).unwrap_or_default().trim().to_string());
        from = at + 1;
    }
    out.push(left.get(from..).unwrap_or_default().trim().to_string());
    out
}

/// The single-capital names of `text`, each once, in order.
fn letters(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in lex(text).tokens {
        let name = text
            .get(t.span.start as usize..t.span.end as usize)
            .unwrap_or_default();
        if t.kind == TokenKind::Upper && name.len() == 1 && !out.iter().any(|l| l == name) {
            out.push(name.to_string());
        }
    }
    out
}

/// The shape file for package `root`: a file of its root module that
/// declares the shape's function and imports the module each qualifier
/// of the shape names. A bare name that only non-root modules of the
/// package declare first takes its module's qualifier (QY-2). A qualifier
/// that names a std module and package modules stands for the one that
/// declares the name. An error when a name or a qualifier may mean more
/// than one module.
pub(crate) fn shape_file(shape: &mut Shape, root: &PackageSource) -> Result<String, String> {
    let manifest = std::str::from_utf8(&root.manifest)
        .ok()
        .and_then(|t| crate::manifest::read(&SourceFile::new("agl.toml", t)).0);
    let (package, handles) = manifest.map_or((String::new(), Vec::new()), |m| {
        let handles: Vec<String> = m.dependencies.into_iter().map(|d| d.handle).collect();
        (m.name, handles)
    });
    let declared = package_types(&package, &root.files);
    let last = |m: &str| m.rsplit('.').next().unwrap_or_default().to_string();
    shape.qualify(&|name| {
        let prelude = std_lib::PRELUDE_TYPES.contains(&name)
            || std_lib::PRELUDE_REFINEMENTS.contains(&name)
            || std_lib::PRELUDE_INTERFACES.contains(&name);
        let here = declared.get(&package).is_some_and(|ts| ts.contains(name));
        if prelude || here {
            return Ok(None);
        }
        let at: Vec<&String> = declared
            .iter()
            .filter(|(m, ts)| **m != package && ts.contains(name))
            .map(|(m, _)| m)
            .collect();
        match at.as_slice() {
            [] => Ok(None),
            [m] => Ok(Some(last(m))),
            many => Err(ambiguous(name, many.iter().map(|m| format!("{m}.{name}")))),
        }
    })?;
    let mut bound: Vec<(String, String)> = Vec::new();
    for (q, name) in shape.qualified_names() {
        let mut cands: Vec<(String, bool)> = Vec::new();
        if let Some(m) = std_lib::module(&q) {
            let declares = !m.closed || m.types.iter().any(|(t, _)| *t == name);
            cands.push((format!("std.{q}"), declares));
        }
        for (m, ts) in &declared {
            if *m != package && last(m) == q {
                cands.push((m.clone(), ts.contains(&name)));
            }
        }
        if handles.contains(&q) {
            cands.push((q.clone(), true));
        }
        let yes: Vec<String> = cands.iter().filter(|c| c.1).map(|c| c.0.clone()).collect();
        let pick = match (cands.as_slice(), yes.as_slice()) {
            ([], _) => continue,
            ([(one, _)], _) | (_, [one]) => one.clone(),
            _ => {
                let all = cands.iter().map(|(m, _)| format!("{m}.{name}"));
                return Err(ambiguous(&format!("{q}.{name}"), all));
            }
        };
        match bound.iter().find(|(b, _)| *b == q) {
            Some((_, prev)) if *prev != pick => {
                let all = [prev.clone(), pick].map(|m| format!("{m}.*"));
                return Err(ambiguous(&q, all.into_iter()));
            }
            Some(_) => {}
            None => bound.push((q, pick)),
        }
    }
    let mut s = format!("module {package}\n\n");
    for (_, i) in &bound {
        s.push_str(&format!("import {i}\n"));
    }
    s.push('\n');
    s.push_str(&shape.header());
    s.push('\n');
    Ok(s)
}

/// The usage error for `name`, which may mean each of `all`.
fn ambiguous(name: &str, all: impl Iterator<Item = String>) -> String {
    format!(
        "`{name}` in the shape is ambiguous: {}",
        all.collect::<Vec<_>>().join(", ")
    )
}

/// The types and interfaces each module of the package's shipped files
/// declares, by module path.
fn package_types(package: &str, files: &[(String, Vec<u8>)]) -> BTreeMap<String, HashSet<String>> {
    let mut out: BTreeMap<String, HashSet<String>> = BTreeMap::new();
    for (path, bytes) in files {
        if !path.starts_with("src/") || FileKind::of(path) != FileKind::Shipped {
            continue;
        }
        let Ok(src) = std::str::from_utf8(bytes) else {
            continue;
        };
        let parsed = parse_file(src);
        let ast = Ast {
            src,
            parsed: &parsed,
        };
        let Some(root) = ast.tree().root() else {
            continue;
        };
        let names = out.entry(module_path(package, path)).or_default();
        for item in ast.nodes(root) {
            let decl = matches!(
                ast.kind(item),
                Some(SyntaxKind::TypeDecl | SyntaxKind::InterfaceDecl)
            );
            if let Some(name) = ast.upper(item).filter(|_| decl) {
                names.insert(ast.text(name).to_string());
            }
        }
    }
    out
}

/// How each candidate fits the shape in unit `unit`: the hits, best tier
/// first per candidate; an error when a type of the shape does not lower.
/// `None` when the unit holds no shape function.
pub(crate) fn classify(
    env: &Env<'_>,
    unit: usize,
    cands: &[(EntryId, Sig)],
) -> Option<Result<Vec<Hit>, String>> {
    let ast = env.ast(unit)?;
    let root = ast.tree().root()?;
    let (f, any) = ast.nodes(root).find_map(|n| {
        let name = ast.text(ast.lower(n)?);
        (ast.kind(n) == Some(SyntaxKind::FnDecl) && (name == SHAPE_FN || name == ANY_FN))
            .then_some((n, name == ANY_FN))
    })?;
    let sig = env.sig(unit, f, None);
    let texts = param_texts(&ast, f);
    let result_text = result_type(&ast, f)
        .map(|r| ast.one_line(ast.span(r)))
        .unwrap_or_default();
    for (text, t) in texts.iter().zip(&sig.params).map(|(x, p)| (x, &p.ty)) {
        if has_unknown(t, 0) {
            return Some(Err(format!("`{text}` in the shape is not a type")));
        }
    }
    if !any && has_unknown(&sig.result, 0) {
        return Some(Err(format!("`{result_text}` in the shape is not a type")));
    }
    let shape = Wanted {
        params: sig.params.iter().map(|p| p.ty.clone()).collect(),
        texts,
        result: (!any).then_some((sig.result.clone(), result_text)),
    };
    let mut m = Matcher {
        env,
        binds: Vec::new(),
        steps: 0,
    };
    let hits = cands
        .iter()
        .filter_map(|(id, c)| m.fit(&shape, c, unit).map(|(tier, note)| (id, tier, note)))
        .map(|(&entry, tier, note)| Hit { entry, tier, note })
        .collect();
    Some(Ok(hits))
}

/// Each parameter type of function `f` as written.
fn param_texts(ast: &Ast<'_>, f: u32) -> Vec<String> {
    let Some(list) = ast.node_of(f, SyntaxKind::ParamList) else {
        return Vec::new();
    };
    ast.nodes(list)
        .filter_map(|p| {
            ast.nodes(p)
                .find(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
        })
        .map(|t| ast.one_line(ast.span(t)))
        .collect()
}

/// The shape as lowered: its types, as written too, and its result
/// (`None` for `...`).
struct Wanted {
    params: Vec<Ty>,
    texts: Vec<String>,
    result: Option<(Ty, String)>,
}

/// What a finished match also asks: the results to unify, and the type
/// parameters whose bounds must hold.
struct End<'s> {
    result: Option<(&'s Ty, &'s Ty)>,
    tparams: &'s [ParamId],
}

/// Unifies shape types with a candidate's (rules 1 to 3). Shape letters
/// and candidate type parameters are both variables, told apart by their
/// `ParamId`; `binds` is a trail cut back on each backtrack.
struct Matcher<'x, 'a> {
    env: &'x Env<'a>,
    binds: Vec<(ParamId, Ty)>,
    steps: usize,
}

impl Matcher<'_, '_> {
    /// The best tier of candidate `c` for `shape`, with its note; `None`
    /// when it fits no tier. Types are shown as `unit` writes them.
    fn fit(&mut self, shape: &Wanted, c: &Sig, unit: usize) -> Option<(u8, Option<String>)> {
        let cand: Vec<Ty> = c
            .receiver
            .iter()
            .map(|(_, t)| t.clone())
            .chain(c.params.iter().map(|p| p.ty.clone()))
            .collect();
        if cand.len() > MAX_PARAMS + 1 || cand.iter().chain([&c.result]).any(|t| has_unknown(t, 0))
        {
            return None;
        }
        let tparams = c.tparams.as_slice();
        let result = shape.result.as_ref().map(|(t, _)| (t, &c.result));
        if self.matches(&shape.params, &cand, &End { result, tparams }) {
            return Some((0, None));
        }
        if let Some((want, text)) = &shape.result {
            if let Some((wrap, inner)) = wrapped(&c.result) {
                let end = End {
                    result: Some((want, inner)),
                    tparams,
                };
                if self.matches(&shape.params, &cand, &end) {
                    return Some((1, Some(format!("returns {wrap}, not {text}"))));
                }
            }
            let end = End {
                result: None,
                tparams,
            };
            if self.matches(&shape.params, &cand, &end) {
                let have = self.env.show_ty(unit, &c.result);
                return Some((2, Some(format!("returns {have}, not {text}"))));
            }
        }
        let end = End { result, tparams };
        if cand.len() == shape.params.len() + 1 {
            for k in 0..cand.len() {
                let rest = without(&cand, k);
                if self.matches(&shape.params, &rest, &end) {
                    let extra = cand.get(k).map(|t| self.env.show_ty(unit, t));
                    let extra = extra.unwrap_or_default();
                    return Some((3, Some(format!("takes one more parameter: {extra}"))));
                }
            }
        }
        if cand.len() + 1 == shape.params.len() {
            for k in 0..shape.params.len() {
                let rest = without(&shape.params, k);
                if self.matches(&rest, &cand, &end) {
                    let missing = shape.texts.get(k).cloned().unwrap_or_default();
                    return Some((3, Some(format!("lacks a parameter: {missing}"))));
                }
            }
        }
        None
    }

    /// Whether `shape` and `cand` pair off as multisets with `end` met.
    fn matches(&mut self, shape: &[Ty], cand: &[Ty], end: &End<'_>) -> bool {
        if shape.len() != cand.len() {
            return false;
        }
        self.binds.clear();
        self.steps = 0;
        let mut used = vec![false; cand.len()];
        self.assign(shape, cand, &mut used, 0, end)
    }

    /// Pairs shape type `i` on with an unused candidate type, backtracking.
    fn assign(
        &mut self,
        shape: &[Ty],
        cand: &[Ty],
        used: &mut [bool],
        i: usize,
        end: &End<'_>,
    ) -> bool {
        let Some(s) = shape.get(i) else {
            return self.finish(end);
        };
        for (j, c) in cand.iter().enumerate() {
            if used.get(j) != Some(&false) {
                continue;
            }
            let mark = self.binds.len();
            if self.unify(s, c, 0) {
                if let Some(u) = used.get_mut(j) {
                    *u = true;
                }
                if self.assign(shape, cand, used, i + 1, end) {
                    return true;
                }
                if let Some(u) = used.get_mut(j) {
                    *u = false;
                }
            }
            self.binds.truncate(mark);
        }
        false
    }

    /// The results unify and every bound holds (rule 2).
    fn finish(&mut self, end: &End<'_>) -> bool {
        let mark = self.binds.len();
        let fits = end.result.is_none_or(|(s, c)| self.unify(s, c, 0)) && self.bounds_hold(end);
        if !fits {
            self.binds.truncate(mark);
        }
        fits
    }

    /// Each candidate type parameter's bounds, judged by the checker on
    /// what it is bound to. A binding that still holds a variable (a
    /// shape letter stands for any type) is not judged.
    fn bounds_hold(&self, end: &End<'_>) -> bool {
        for q in end.tparams {
            let t = self.deep(&Ty::Param(q.clone()), 0);
            if has_param(&t, 0) || has_unknown(&t, 0) {
                continue;
            }
            for b in self.env.bounds(q) {
                let b = b.subst(&|p| Some(self.deep(&Ty::Param(p.clone()), 0)));
                if b.args.iter().any(|a| has_param(a, 0) || has_unknown(a, 0)) {
                    continue;
                }
                if self.env.implements(&t, &b) == Tri::No {
                    return false;
                }
            }
        }
        true
    }

    fn bound(&self, p: &ParamId) -> Option<&Ty> {
        self.binds
            .iter()
            .rev()
            .find(|(q, _)| q == p)
            .map(|(_, t)| t)
    }

    /// `t` with the variables at its head followed.
    fn head(&self, t: &Ty) -> Ty {
        let mut t = t.clone();
        for _ in 0..=self.binds.len() {
            match &t {
                Ty::Param(p) => match self.bound(p) {
                    Some(b) => t = b.clone(),
                    None => return t,
                },
                _ => return t,
            }
        }
        Ty::Unknown
    }

    /// `t` with every bound variable put in.
    fn deep(&self, t: &Ty, depth: usize) -> Ty {
        if depth > MAX_TY_DEPTH {
            return Ty::Unknown;
        }
        let all = |ts: &[Ty]| ts.iter().map(|x| self.deep(x, depth + 1)).collect();
        match self.head(t) {
            Ty::Named(d, args) => Ty::Named(d, all(&args)),
            Ty::Tuple(ts) => Ty::Tuple(all(&ts)),
            Ty::Union(ts) => Ty::Union(all(&ts)),
            Ty::Fn(ps, r) => Ty::Fn(
                ps.iter()
                    .map(|(m, x)| (*m, self.deep(x, depth + 1)))
                    .collect(),
                Box::new(self.deep(&r, depth + 1)),
            ),
            other => other,
        }
    }

    /// Whether variable `p` occurs in `t`.
    fn occurs(&self, p: &ParamId, t: &Ty, depth: usize) -> bool {
        if depth > MAX_TY_DEPTH {
            return true;
        }
        match self.head(t) {
            Ty::Param(q) => q == *p,
            Ty::Named(_, ts) | Ty::Tuple(ts) | Ty::Union(ts) => {
                ts.iter().any(|x| self.occurs(p, x, depth + 1))
            }
            Ty::Fn(ps, r) => {
                ps.iter().any(|(_, x)| self.occurs(p, x, depth + 1))
                    || self.occurs(p, &r, depth + 1)
            }
            _ => false,
        }
    }

    /// Unifies shape type `s` with candidate type `c`. A refinement in
    /// the candidate also matches each level of its base chain (rule 3).
    fn unify(&mut self, s: &Ty, c: &Ty, depth: usize) -> bool {
        self.steps += 1;
        if depth > MAX_TY_DEPTH || self.steps > MAX_STEPS {
            return false;
        }
        let (s, c) = (self.head(s), self.head(c));
        match (&s, &c) {
            (Ty::Unknown, _) | (_, Ty::Unknown) => return false,
            _ if s == c => return true,
            (_, Ty::Param(p)) | (Ty::Param(p), _) => {
                let other = if matches!(c, Ty::Param(_)) { &s } else { &c };
                if self.occurs(p, other, 0) {
                    return false;
                }
                self.binds.push((p.clone(), other.clone()));
                return true;
            }
            _ => {}
        }
        let mark = self.binds.len();
        if self.same_head(&s, &c, depth) {
            return true;
        }
        self.binds.truncate(mark);
        let bases: Vec<Ty> = self.env.levels(&c).skip(1).collect();
        for b in bases {
            if self.unify(&s, &b, depth + 1) {
                return true;
            }
            self.binds.truncate(mark);
        }
        false
    }

    /// `s` and `c` have one head, and their parts unify.
    fn same_head(&mut self, s: &Ty, c: &Ty, depth: usize) -> bool {
        match (s, c) {
            (Ty::Named(a, xs), Ty::Named(b, ys)) => a == b && self.all(xs, ys, depth),
            (Ty::Tuple(xs), Ty::Tuple(ys)) | (Ty::Union(xs), Ty::Union(ys)) => {
                self.all(xs, ys, depth)
            }
            (Ty::Fn(xs, r), Ty::Fn(ys, q)) => {
                xs.len() == ys.len()
                    && xs
                        .iter()
                        .zip(ys)
                        .all(|((m, x), (n, y))| m == n && self.unify(x, y, depth + 1))
                    && self.unify(r, q, depth + 1)
            }
            _ => false,
        }
    }

    fn all(&mut self, xs: &[Ty], ys: &[Ty], depth: usize) -> bool {
        xs.len() == ys.len() && xs.iter().zip(ys).all(|(x, y)| self.unify(x, y, depth + 1))
    }
}

/// `Option<X>` or `Result<X, _>`: the wrapper's name and `X`.
fn wrapped(t: &Ty) -> Option<(&'static str, &Ty)> {
    match t {
        Ty::Named(crate::types::Def::Prelude(n @ ("Option" | "Result")), args) => {
            Some((*n, args.first()?))
        }
        _ => None,
    }
}

fn without(ts: &[Ty], k: usize) -> Vec<Ty> {
    ts.iter()
        .enumerate()
        .filter(|(i, _)| *i != k)
        .map(|(_, t)| t.clone())
        .collect()
}

fn has_unknown(t: &Ty, depth: usize) -> bool {
    any_part(t, depth, &|x| matches!(x, Ty::Unknown))
}

fn has_param(t: &Ty, depth: usize) -> bool {
    any_part(t, depth, &|x| matches!(x, Ty::Param(_)))
}

/// Whether `t` or a part of it is one `hit` picks; past
/// [`MAX_TY_DEPTH`], yes.
fn any_part(t: &Ty, depth: usize, hit: &dyn Fn(&Ty) -> bool) -> bool {
    if depth > MAX_TY_DEPTH || hit(t) {
        return true;
    }
    match t {
        Ty::Named(_, ts) | Ty::Tuple(ts) | Ty::Union(ts) => {
            ts.iter().any(|x| any_part(x, depth + 1, hit))
        }
        Ty::Fn(ps, r) => {
            ps.iter().any(|(_, x)| any_part(x, depth + 1, hit)) || any_part(r, depth + 1, hit)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(text: &str) -> (Vec<String>, Option<String>) {
        let s = Shape::parse(text).expect("a shape");
        (s.params, s.result)
    }

    #[test]
    fn the_leftmost_arrow_whose_sides_parse_splits() {
        assert_eq!(
            split("Int -> fn(Int) -> Int"),
            (vec!["Int".to_string()], Some("fn(Int) -> Int".to_string()))
        );
        assert_eq!(
            split("List<fn(Int) -> Int>, fn(Int) -> Int -> Bool"),
            (
                vec![
                    "List<fn(Int) -> Int>".to_string(),
                    "fn(Int) -> Int".to_string()
                ],
                Some("Bool".to_string())
            )
        );
    }

    #[test]
    fn no_parameters_and_any_result() {
        assert_eq!(split("-> Bytes"), (Vec::new(), Some("Bytes".to_string())));
        assert_eq!(split("Io -> ..."), (vec!["Io".to_string()], None));
    }

    #[test]
    fn letters_become_type_parameters() {
        let s = Shape::parse("T, List<T> -> U").expect("a shape");
        assert_eq!(s.letters, ["T", "U"]);
        assert!(
            s.header()
                .starts_with("fn agl_query_shape<T, U>(p0: T, p1: List<T>)")
        );
    }

    #[test]
    fn a_bare_name_takes_its_qualifier_and_a_written_one_keeps_its_own() {
        let mut s = Shape::parse("Point, geo.Point -> List<Point>").expect("a shape");
        s.qualify(&|n| Ok((n == "Point").then(|| "geo".to_string())))
            .expect("qualified");
        assert_eq!(s.params, ["geo.Point", "geo.Point"]);
        assert_eq!(s.result.as_deref(), Some("List<geo.Point>"));
        assert_eq!(
            s.qualified_names(),
            vec![("geo".to_string(), "Point".to_string()); 3]
        );
    }

    #[test]
    fn each_qualified_name_is_found() {
        let s = Shape::parse("fs.File, Option<time.Instant> -> Int").expect("a shape");
        assert_eq!(
            s.qualified_names(),
            [
                ("fs".to_string(), "File".to_string()),
                ("time".to_string(), "Instant".to_string())
            ]
        );
    }

    #[test]
    fn what_is_not_a_shape() {
        for bad in [
            "",
            "Int",
            "... -> Int",
            "Int -> List<...>",
            "Int, -> Int",
            "Int -> Int -> ",
        ] {
            assert!(Shape::parse(bad).is_err(), "{bad}");
        }
    }

    /// Each candidate of package `src` that fits `shape`, by qualified
    /// name, with its tier.
    fn found(src: &str, shape: &str) -> Vec<(String, u8)> {
        let mut root = PackageSource {
            manifest: b"[package]\nname = \"app\"\n".to_vec(),
            files: vec![("src/main.agl".to_string(), src.as_bytes().to_vec())],
        };
        let mut shape = Shape::parse(shape).expect("a shape");
        let file = shape_file(&mut shape, &root).expect("a shape file");
        root.files
            .push((super::super::QUERY_FILE.to_string(), file.into_bytes()));
        let ran = crate::run_program(
            root,
            std::collections::HashMap::new(),
            Vec::new(),
            crate::Want::Query,
            crate::Ask::default(),
            Some(Vec::new()),
            None,
        );
        let idx = ran.index.expect("the manifest loads");
        let hits = idx.found.clone().expect("a shape").expect("it lowers");
        hits.iter()
            .filter(|h| idx.items[h.entry].module == "app")
            .map(|h| (idx.items[h.entry].qualified.clone(), h.tier))
            .collect()
    }

    fn twelve(name: &str) -> String {
        let params: Vec<String> = (0..12).map(|i| format!("p{i}: Int")).collect();
        format!(
            "module app\n\nfn {name}({}) -> Int {{\n  p0\n}}\n",
            params.join(", ")
        )
    }

    /// MAX_PARAMS types on each side are searched.
    #[test]
    fn twelve_parameters_match() {
        let shape = format!("{} -> Int", ["Int"; MAX_PARAMS].join(", "));
        assert_eq!(
            found(&twelve("wide"), &shape),
            [("app.wide".to_string(), 0)]
        );
    }

    /// With every pairing fitting and the result not, the search would
    /// try 12! pairings; MAX_STEPS cuts it off, and the closest tier
    /// (which ignores the result) still finds the candidate.
    #[test]
    fn the_step_limit_cuts_off_a_hopeless_search() {
        let shape = format!("{} -> String", ["Int"; MAX_PARAMS].join(", "));
        let started = std::time::Instant::now();
        assert_eq!(
            found(&twelve("wide"), &shape),
            [("app.wide".to_string(), 2)]
        );
        assert!(started.elapsed() < std::time::Duration::from_secs(20));
    }

    /// `T, List<T>` against `fn<A>(A, A)` would bind `A` to `List<A>`:
    /// the occurs check refuses it.
    #[test]
    fn a_letter_does_not_bind_a_type_that_holds_it() {
        let src = "module app\n\nfn same<A>(x: A, y: A) -> Bool {\n  true\n}\n";
        assert!(found(src, "T, List<T> -> Bool").is_empty());
        let src = "module app\n\nfn id<A>(x: A) -> A {\n  x\n}\n";
        assert!(
            found(src, "T -> List<T>")
                .iter()
                .all(|(_, tier)| *tier != 0)
        );
        assert_eq!(found(src, "T -> T"), [("app.id".to_string(), 0)]);
    }

    #[test]
    fn a_long_shape_is_refused_before_it_is_split() {
        let arrows = vec!["Int"; MAX_ARROWS + 2].join(" -> ");
        let err = Shape::parse(&arrows).expect_err("too many arrows");
        assert!(err.contains("at most 16"), "{err}");
        let wide = format!("{} -> Int", vec!["Int"; 200].join(", "));
        let err = Shape::parse(&wide).expect_err("too long");
        assert!(err.contains("at most 512"), "{err}");
        let many = vec!["Int"; 8000].join(" -> ");
        let started = std::time::Instant::now();
        assert!(Shape::parse(&many).is_err());
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
    }
}
