//! The pure std and prelude signatures of DOC-SPEC 13 (design 027),
//! read from the interface text under `crates/agl-check/std/` and lowered
//! once per check into a table keyed by owner and name. The text's syntax
//! tree is dropped after lowering, so no per-file pass sees it.

use super::env::{Param, Sig};
use super::ty::{Bound, Def, Mode, ParamId, Prim, Ty};
use crate::std_lib;
use crate::syntax::Ast;
use agl_syntax::{Child, Keyword, Punct, SyntaxKind, TokenKind};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// The embedded files: the module each one fills (`None` for the prelude's
/// methods) and its text.
const FILES: &[(Option<&str>, &str)] = &[
    (None, include_str!("../../std/prelude.agli")),
    (Some("string"), include_str!("../../std/string.agli")),
    (Some("math"), include_str!("../../std/math.agli")),
    (Some("bytes"), include_str!("../../std/bytes.agli")),
    (Some("list"), include_str!("../../std/list.agli")),
];

/// The `unit` of the type parameters of the first std file; file `i` has
/// `STD_UNIT - i`. Below the prelude's `usize::MAX`, and far above any
/// package unit.
const STD_UNIT: usize = usize::MAX - 1;

/// Whether a type parameter is one of the std signatures'.
pub(crate) fn is_std_param(p: &ParamId) -> bool {
    p.unit <= STD_UNIT && p.unit > STD_UNIT - FILES.len()
}

/// The type whose members a std listing gives: `Int`, `List`, …
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Owner {
    Prim(Prim),
    Prelude(&'static str),
}

/// The prelude types whose members section 13 lists, besides the
/// primitives `Int`, `Float`, `String` and `Bytes`.
const PRELUDE_OWNERS: &[&str] = &["List", "Map", "Set", "Option", "Result", "Seq"];

impl Owner {
    /// The owner of `t`'s std members: its head, when DOC-SPEC 4 or 13
    /// lists it (every number type, `String`, `Bytes`, the containers).
    /// A refinement is not an owner; its base is (`Env::method_of`).
    pub(crate) fn of(t: &Ty) -> Option<Owner> {
        match t {
            Ty::Prim(p) if *p != Prim::Bool => Some(Owner::Prim(*p)),
            Ty::Named(Def::Prelude(n), _) if PRELUDE_OWNERS.contains(n) => Some(Owner::Prelude(n)),
            _ => None,
        }
    }

    /// The owner a type name in a path names: `Int` in `Int.parse`.
    pub(crate) fn named(name: &str) -> Option<Owner> {
        match Prim::from_name(name) {
            Some(p) => Owner::of(&Ty::Prim(p)),
            None => PRELUDE_OWNERS
                .iter()
                .find(|n| **n == name)
                .map(|n| Owner::Prelude(n)),
        }
    }

    /// The owner's name, as its `impl` header writes it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Owner::Prim(p) => p.name(),
            Owner::Prelude(n) => n,
        }
    }

    /// The owner as a type, with fresh-able parameters: `List<T>` is
    /// `List` with no arguments; only its head matters to a lookup.
    pub(crate) fn ty(self) -> Ty {
        match self {
            Owner::Prim(p) => Ty::Prim(p),
            Owner::Prelude(n) => Ty::prelude(n, Vec::new()),
        }
    }
}

/// The lowered std signatures.
#[derive(Default)]
pub(crate) struct StdSigs {
    members: HashMap<Owner, HashMap<String, Rc<Sig>>>,
    functions: HashMap<&'static str, HashMap<String, Rc<Sig>>>,
    /// The constants of std modules (`math.pi`), by module and name.
    constants: HashMap<&'static str, HashMap<String, Ty>>,
    bounds: HashMap<ParamId, Vec<Bound>>,
    /// The type parameters an `impl` header line declares, as opposed to a
    /// member's own: an unmet bound on one is worded as an impl's (MB-5).
    header_params: HashSet<ParamId>,
}

impl StdSigs {
    /// Parses and lowers every embedded file.
    pub(crate) fn load() -> StdSigs {
        let mut out = StdSigs::default();
        for (i, (module, src)) in FILES.iter().enumerate() {
            let parsed = agl_syntax::parse_interface(src);
            let ast = Ast {
                src,
                parsed: &parsed,
            };
            Lower {
                ast,
                unit: STD_UNIT - i,
                out: &mut out,
                unknown: false,
            }
            .file(*module);
        }
        out
    }

    /// Member `name` of `t`'s owner: a method or an associated function.
    pub(crate) fn member(&self, t: &Ty, name: &str) -> Option<&Rc<Sig>> {
        self.members.get(&Owner::of(t)?)?.get(name)
    }

    /// Function `name` of std module `module`.
    pub(crate) fn function(&self, module: &str, name: &str) -> Option<&Rc<Sig>> {
        self.functions.get(module)?.get(name)
    }

    /// Constant `name` of std module `module`.
    pub(crate) fn constant(&self, module: &str, name: &str) -> Option<&Ty> {
        self.constants.get(module)?.get(name)
    }

    /// The names a std module's embedded file declares, functions and
    /// constants alike.
    #[cfg(test)]
    fn names(&self, module: &str) -> Vec<&str> {
        let fs = self
            .functions
            .get(module)
            .into_iter()
            .flat_map(|m| m.keys());
        let cs = self
            .constants
            .get(module)
            .into_iter()
            .flat_map(|m| m.keys());
        let mut out: Vec<&str> = fs.chain(cs).map(String::as_str).collect();
        out.sort_unstable();
        out
    }

    /// Every `(owner, name)` the embedded files declare: a type's members
    /// under the type's name, a module's functions and constants under the
    /// module's name. Sorted.
    pub(crate) fn listing(&self) -> Vec<(String, String)> {
        let members = self
            .members
            .iter()
            .flat_map(|(o, m)| m.keys().map(move |n| (o.name().to_string(), n.clone())));
        let functions = self
            .functions
            .iter()
            .flat_map(|(o, m)| m.keys().map(move |n| (o.to_string(), n.clone())));
        let constants = self
            .constants
            .iter()
            .flat_map(|(o, m)| m.keys().map(move |n| (o.to_string(), n.clone())));
        let mut out: Vec<_> = members.chain(functions).chain(constants).collect();
        out.sort_unstable();
        out
    }

    /// The written bounds of a std type parameter.
    pub(crate) fn bounds(&self, p: &ParamId) -> Vec<Bound> {
        self.bounds.get(p).cloned().unwrap_or_default()
    }

    /// Whether `p` is declared by an `impl` header line.
    pub(crate) fn is_header_param(&self, p: &ParamId) -> bool {
        self.header_params.contains(p)
    }
}

/// The lowering of one file.
struct Lower<'a, 'o> {
    ast: Ast<'a>,
    unit: usize,
    out: &'o mut StdSigs,
    /// A name the lowering could not resolve, or a member listed twice:
    /// a defect in the embedded text, which a unit test rules out.
    unknown: bool,
}

/// The current `impl` header: its owner, the owner as a type with the
/// header's parameters, and those parameters.
struct Header {
    owner: Owner,
    ty: Ty,
    params: Vec<ParamId>,
}

impl Lower<'_, '_> {
    fn file(&mut self, module: Option<&'static str>) {
        let ast = self.ast;
        let Some(root) = ast.tree().root() else {
            return;
        };
        let mut header: Option<Header> = None;
        for item in ast.nodes(root) {
            match ast.kind(item) {
                Some(SyntaxKind::ImplDecl) => header = self.header(item),
                Some(SyntaxKind::FnDecl) => match (module, &header) {
                    (Some(m), _) => {
                        if let Some((name, sig)) = self.function(item, None) {
                            let fs = self.out.functions.entry(m).or_default();
                            self.unknown |= fs.insert(name, Rc::new(sig)).is_some();
                        }
                    }
                    (None, Some(h)) => {
                        let owner = h.owner;
                        if let Some((name, sig)) = self.function(item, Some(h)) {
                            self.add_member(owner, name, sig);
                        }
                    }
                    (None, None) => self.unknown = true,
                },
                Some(SyntaxKind::AssocSig) => {
                    let Some(h) = &header else {
                        self.unknown = true;
                        continue;
                    };
                    let named = ast.upper(item).and_then(|t| Owner::named(ast.text(t)));
                    if named != Some(h.owner) {
                        self.unknown = true;
                        continue;
                    }
                    let owner = h.owner;
                    if let Some((name, sig)) = self.function(item, Some(h)) {
                        self.add_member(owner, name, sig);
                    }
                }
                Some(SyntaxKind::ConstDecl) => match module {
                    Some(m) => self.constant(m, item),
                    None => self.unknown = true,
                },
                Some(SyntaxKind::ModuleDecl) => {}
                _ => self.unknown = true,
            }
        }
    }

    /// A bodiless `pub let name: Type` of module `m`.
    fn constant(&mut self, m: &'static str, item: u32) {
        let ast = self.ast;
        let Some(name) = ast.lower(item).map(|t| ast.text(t).to_string()) else {
            self.unknown = true;
            return;
        };
        let ty = match ast
            .nodes(item)
            .find(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
        {
            Some(t) => self.lower(&[], t, 0),
            None => {
                self.unknown = true;
                Ty::Unknown
            }
        };
        let cs = self.out.constants.entry(m).or_default();
        self.unknown |= cs.insert(name, ty).is_some();
    }

    fn add_member(&mut self, owner: Owner, name: String, sig: Sig) {
        let ms = self.out.members.entry(owner).or_default();
        self.unknown |= ms.insert(name, Rc::new(sig)).is_some();
    }

    /// An `impl [<…>] Owner<…>` header line.
    fn header(&mut self, item: u32) -> Option<Header> {
        let ast = self.ast;
        let params = self.params(item, item);
        self.out.header_params.extend(params.iter().cloned());
        let target = ast
            .nodes(item)
            .find(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))?;
        let scope = vec![params.clone()];
        let ty = self.lower(&scope, target, 0);
        let owner = Owner::of(&ty);
        if owner.is_none() {
            self.unknown = true;
        }
        Some(Header {
            owner: owner?,
            ty,
            params,
        })
    }

    /// The type parameters `TypeParams` of node `n` declare, owned by
    /// `owner`, with their bounds recorded.
    fn params(&mut self, n: u32, owner: u32) -> Vec<ParamId> {
        let ast = self.ast;
        let Some(tp) = ast.node_of(n, SyntaxKind::TypeParams) else {
            return Vec::new();
        };
        let mut ids = Vec::new();
        for (index, p) in ast.nodes(tp).enumerate() {
            let Some(t) = ast.upper(p) else {
                self.unknown = true;
                continue;
            };
            let id = ParamId {
                unit: self.unit,
                owner,
                index,
                name: Rc::from(ast.text(t)),
            };
            let mut bounds = Vec::new();
            for b in ast.bounds(p) {
                match std_lib::PRELUDE_INTERFACES
                    .iter()
                    .find(|i| **i == ast.text(b.name))
                {
                    Some(i) => bounds.push(Bound::bare(Def::Prelude(i))),
                    None => self.unknown = true,
                }
            }
            if !bounds.is_empty() {
                self.out.bounds.insert(id.clone(), bounds);
            }
            ids.push(id);
        }
        ids
    }

    /// A `FnDecl` or `AssocSig` as a signature: the header's parameters
    /// first, the function's own last (so explicit type arguments bind
    /// them, decision SL-8). Reads a parameter list as `Env::sig` does
    /// (modes, labels after `;`, the receiver); keep the two in step.
    fn function(&mut self, f: u32, header: Option<&Header>) -> Option<(String, Sig)> {
        let ast = self.ast;
        let name = ast.lower(f).map(|t| ast.text(t).to_string())?;
        let own = self.params(f, f);
        let mut scope: Vec<Vec<ParamId>> = Vec::new();
        let mut tparams: Vec<ParamId> = Vec::new();
        if let Some(h) = header {
            scope.push(h.params.clone());
            tparams.extend(h.params.iter().cloned());
        }
        scope.push(own.clone());
        tparams.extend(own);
        let mut params = Vec::new();
        let mut receiver = None;
        if let Some(list) = ast.node_of(f, SyntaxKind::ParamList) {
            let mut labeled = false;
            for c in ast.tree().children(list) {
                match c {
                    Child::Token(t) => {
                        if ast.token(*t).map(|k| k.kind) == Some(TokenKind::Punct(Punct::Semi)) {
                            labeled = true;
                        }
                    }
                    Child::Node(p) => {
                        let mode = if ast.has_keyword(*p, Keyword::Mut) {
                            Mode::Mut
                        } else if ast.has_keyword(*p, Keyword::Take) {
                            Mode::Take
                        } else {
                            Mode::Read
                        };
                        if ast.has_keyword(*p, Keyword::SelfValue) {
                            match header {
                                Some(h) => receiver = Some((mode, h.ty.clone())),
                                None => self.unknown = true,
                            }
                            continue;
                        }
                        let ty = match ast
                            .nodes(*p)
                            .find(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
                        {
                            Some(t) => self.lower(&scope, t, 0),
                            None => {
                                self.unknown = true;
                                Ty::Unknown
                            }
                        };
                        let pname = ast.lower(*p).map(|t| ast.text(t)).unwrap_or_default();
                        params.push(Param {
                            node: 0,
                            name: pname.to_string(),
                            labeled,
                            mode,
                            ty,
                        });
                    }
                }
            }
        }
        let result = match super::env::result_type(&ast, f) {
            Some(r) => self.lower(&scope, r, 0),
            None => Ty::Unit,
        };
        Some((
            name,
            Sig {
                params,
                result,
                tparams,
                receiver,
            },
        ))
    }

    /// A written type: a primitive, a prelude type, `()`, a tuple, a
    /// function type, or a type parameter in `scope`.
    fn lower(&mut self, scope: &[Vec<ParamId>], n: u32, depth: usize) -> Ty {
        let ast = self.ast;
        if depth > super::ty::MAX_DEPTH {
            self.unknown = true;
            return Ty::Unknown;
        }
        let kids = |this: &mut Self, n: u32| -> Vec<Ty> {
            ast.nodes(n)
                .filter(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
                .map(|c| this.lower(scope, c, depth + 1))
                .collect()
        };
        match ast.kind(n) {
            Some(SyntaxKind::UnitType) => Ty::Unit,
            Some(SyntaxKind::ParenType) => kids(self, n).into_iter().next().unwrap_or(Ty::Unknown),
            Some(SyntaxKind::TupleType) => Ty::Tuple(kids(self, n)),
            Some(SyntaxKind::FnType) => {
                let mut ts = kids(self, n);
                let arrow = ast
                    .tokens(n)
                    .any(|t| ast.token(t).map(|k| k.kind) == Some(TokenKind::Punct(Punct::Arrow)));
                let result = if arrow {
                    ts.pop().unwrap_or(Ty::Unknown)
                } else {
                    Ty::Unit
                };
                Ty::Fn(
                    ts.into_iter().map(|t| (Mode::Read, t)).collect(),
                    Box::new(result),
                )
            }
            Some(SyntaxKind::PathType) => {
                let Some(t) = ast.upper(n) else {
                    self.unknown = true;
                    return Ty::Unknown;
                };
                let name = ast.text(t);
                let args = ast
                    .node_of(n, SyntaxKind::TypeArgs)
                    .map(|a| kids(self, a))
                    .unwrap_or_default();
                for ids in scope.iter().rev() {
                    if let Some(p) = ids.iter().find(|p| &*p.name == name) {
                        return Ty::Param(p.clone());
                    }
                }
                if let Some(p) = Prim::from_name(name) {
                    return Ty::Prim(p);
                }
                match std_lib::PRELUDE_TYPES.iter().find(|x| **x == name) {
                    Some(x) => Ty::prelude(x, args),
                    None => {
                        self.unknown = true;
                        Ty::Unknown
                    }
                }
            }
            _ => {
                self.unknown = true;
                Ty::Unknown
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every embedded file parses clean and lowers with no unresolved name.
    #[test]
    fn std_text_parses_and_lowers() {
        for (i, (module, src)) in FILES.iter().enumerate() {
            let parsed = agl_syntax::parse_interface(src);
            let codes: Vec<&str> = parsed.diagnostics.iter().map(|d| d.code).collect();
            assert!(codes.is_empty(), "{module:?}: {codes:?}");
            let mut out = StdSigs::default();
            let mut l = Lower {
                ast: Ast {
                    src,
                    parsed: &parsed,
                },
                unit: STD_UNIT - i,
                out: &mut out,
                unknown: false,
            };
            l.file(*module);
            assert!(
                !l.unknown,
                "{module:?} has a name the lowering cannot resolve"
            );
        }
    }

    /// The members that carry a bound are exactly decision SL-4's, so a
    /// header's bound cannot leak onto the next member.
    #[test]
    fn bounded_members_are_sl4s() {
        let std = StdSigs::load();
        let mut bounded: Vec<String> = Vec::new();
        for (owner, ms) in &std.members {
            let o = match owner {
                Owner::Prim(p) => p.name(),
                Owner::Prelude(n) => n,
            };
            for (name, sig) in ms {
                if sig.tparams.iter().any(|p| !std.bounds(p).is_empty()) {
                    bounded.push(format!("{o}.{name}"));
                }
            }
        }
        for (m, fs) in &std.functions {
            for (name, sig) in fs {
                if sig.tparams.iter().any(|p| !std.bounds(p).is_empty()) {
                    bounded.push(format!("{m}.{name}"));
                }
            }
        }
        bounded.sort();
        assert_eq!(
            bounded,
            [
                "List.contains",
                "List.sort",
                "List.sort_by",
                "Map.from",
                "Seq.max",
                "Seq.min",
                "Seq.to_set",
                "Set.from",
                "string.debug",
            ]
        );
    }

    /// A module's functions are its own: `std.list` has `concat`, not
    /// `join` (#97).
    #[test]
    fn functions_belong_to_their_module() {
        let std = StdSigs::load();
        assert!(std.function("string", "join").is_some());
        assert!(std.function("list", "join").is_none());
        assert!(std.function("list", "concat").is_some());
        assert_eq!(std.constant("math", "pi"), Some(&Ty::Prim(Prim::Float)));
        assert!(std.constant("math", "sin").is_none());
    }

    #[test]
    fn std_signatures_keep_the_parameter_rules() {
        // E0310 and E0311 hold in std too (#110): no two positional
        // parameters share a type, and no positional parameter is a
        // `Bool`. The std text never goes through the per-file pass.
        let std = StdSigs::load();
        let sigs = std
            .members
            .iter()
            .flat_map(|(o, m)| m.iter().map(move |(n, s)| (format!("{o:?}.{n}"), s)))
            .chain(
                std.functions
                    .iter()
                    .flat_map(|(o, m)| m.iter().map(move |(n, s)| (format!("{o}.{n}"), s))),
            );
        let mut bad: Vec<String> = Vec::new();
        for (name, sig) in sigs {
            let positional: Vec<&Ty> = sig
                .params
                .iter()
                .filter(|p| !p.labeled)
                .map(|p| &p.ty)
                .collect();
            for (i, t) in positional.iter().enumerate() {
                if **t == Ty::Prim(Prim::Bool) || positional[..i].contains(t) {
                    bad.push(name.clone());
                }
            }
        }
        bad.sort();
        assert!(bad.is_empty(), "{bad:?}");
    }

    /// Every module with an embedded file is closed, and the scope walk's
    /// member list (`std_lib::MODULES`) names exactly what the file
    /// declares, so the two cannot drift.
    #[test]
    fn closed_members_match_the_embedded_files() {
        let std = StdSigs::load();
        for (module, _) in FILES {
            let Some(m) = module else { continue };
            let sm = std_lib::module(m).expect("an embedded file's module is listed");
            assert!(sm.closed, "{m}");
            let mut values: Vec<&str> = sm.values.to_vec();
            values.sort_unstable();
            assert_eq!(values, std.names(m), "{m}");
        }
    }
}
