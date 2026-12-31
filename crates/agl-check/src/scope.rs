//! Names in one file (spec sections 1, 3, 5 and 7): E0160 shadowing, E0161
//! unused bindings, E0163 placeholders in plain literals, E0199 unknown
//! names and members, E0197 private members, E0170 uses of deprecated
//! functions, and the name-based foreign idioms.
//!
//! One preorder walk per file with explicit stacks; design notes 006 and
//! 007 give the scope of each binding form and how upper-case names and
//! members resolve.

use crate::deprecate::{Deprecations, FnKey};
use crate::imports::{FileImports, Target, delete_line};
use crate::inline;
use crate::items::{Item, ItemKind, ItemTable, Shape};
use crate::modules::Package;
use crate::std_lib;
use crate::syntax::Ast;
use agl_syntax::diag::{self, Edit, Related};
use agl_syntax::fmt::import_key;
use agl_syntax::{
    Applicability, Diagnostic, Keyword, Span, StrForm, SyntaxKind, TokenKind, WalkEvent,
};
use std::collections::{HashMap, HashSet};

/// Unknown names that are idioms of other languages, and their codes.
const IDIOMS: &[(&str, &str, &str)] = &[
    (
        "throw",
        "foreign-try-catch",
        "there are no exceptions: return an `Err` and propagate it with `?`",
    ),
    (
        "null",
        "foreign-null-value",
        "there is no null: a value that may be absent is an `Option`, `None` or `Some(x)`",
    ),
    (
        "nil",
        "foreign-null-value",
        "there is no nil: a value that may be absent is an `Option`, `None` or `Some(x)`",
    ),
    (
        "undefined",
        "foreign-null-value",
        "there is no undefined: a value that may be absent is an `Option`, `None` or `Some(x)`",
    ),
    (
        "range",
        "foreign-c-for-loop",
        "there is no `range`: loop over a range, `for i in 0..<n { … }`",
    ),
    (
        "this",
        "foreign-class-inheritance",
        "there is no `this`: a method names its receiver `self`",
    ),
    (
        "await",
        "foreign-async-await",
        "there is no `await`: call the function and pass it `Io`",
    ),
    (
        "async",
        "foreign-async-await",
        "there is no `async`: call the function and pass it `Io`",
    ),
    (
        "print",
        "foreign-print-call",
        "printing goes through a capability: `io.console.print(…)` or `io.log.info(…)`",
    ),
    (
        "println",
        "foreign-print-call",
        "printing goes through a capability: `io.console.print(…)` or `io.log.info(…)`",
    ),
    (
        "console",
        "foreign-print-call",
        "printing goes through a capability: `io.console.print(…)` or `io.log.info(…)`",
    ),
    (
        "yield",
        "foreign-yield-statement",
        "there is no `yield`: return a `Seq` built with `Seq.unfold`",
    ),
    (
        "expect",
        "foreign-test-form",
        agl_syntax::codes::TEST_ADVICE,
    ),
    (
        "assert_eq",
        "foreign-test-form",
        agl_syntax::codes::TEST_ADVICE,
    ),
    (
        "assert_ne",
        "foreign-test-form",
        agl_syntax::codes::TEST_ADVICE,
    ),
];

#[derive(Clone, Debug)]
enum Fix {
    None,
    Safe(Span, String),
    Review(Span, String),
}

#[derive(Debug)]
struct Binding {
    name: String,
    span: Span,
    /// Parameters are never reported unused (decision N-5).
    param: bool,
    used: bool,
    fix: Fix,
    /// A `var`, or a `mut` parameter: a place may start here (E0400).
    mutable: bool,
    /// For a whole `let x = e` or `var x = e`: the node of `e`, whose type
    /// decides whether E0161's fix is safe (decision N-15).
    whole: Option<u32>,
    /// A second binding of its name in its form was dropped by E0160: its
    /// uses are not typed (`Resolved.shadowed`).
    twin: bool,
    /// How many closures were open where it was bound: a use inside more
    /// is a capture.
    depth: usize,
    /// The binding form that introduced it (design 615): a name bound
    /// twice in one form is E0160; across forms it shadows.
    form: u32,
    /// The scope it was activated into, as the scope stack's length then:
    /// while it is visible, that scope is still open.
    level: usize,
    /// A later binding of its block rebound its name (E0160, design 629):
    /// its E0161 fix is review only, since `_` guesses the intent.
    rebound: bool,
}

/// What the scope walk resolved in one file, for the type pass.
#[derive(Default)]
pub(crate) struct Resolved {
    /// Each lower-case `NameExpr` that names a local: the binding's id.
    pub(crate) locals: HashMap<u32, usize>,
    /// Each binding node (`BindPat`, `VarStmt`, `Param`, `LamParam`,
    /// `Binder`, `IsPat`): its binding's id.
    pub(crate) binds: HashMap<u32, usize>,
    /// E0161 diagnostics on a whole `let`/`var` binding, by index into the
    /// file's diagnostics, with the node of the bound value and whether
    /// the name starts with `_` (#861).
    pub(crate) wholes: Vec<(usize, u32, bool)>,
    /// Lower-case `NameExpr`s whose name a binding dropped by E0160 would
    /// have bound: the type pass leaves them `Unknown`.
    pub(crate) shadowed: HashSet<u32>,
    /// `Arg`s whose `mut` marker got E0400.
    pub(crate) bad_mut_args: HashSet<u32>,
    /// The root `NameExpr` of each method call's receiver that cannot
    /// change, with why: the type pass reports E0400 when the method takes
    /// `mut self` (design 011).
    pub(crate) frozen: HashMap<u32, Frozen>,
    /// E0199 on a refinement called as a constructor, by index into the
    /// file's diagnostics, with the `CallExpr`: its `R.of` fix stays only
    /// where the call's expected type takes an `Option` (design 013).
    pub(crate) of_fixes: Vec<(usize, u32)>,
    /// E0163 diagnostics, by index into the file's diagnostics, with the
    /// `StringLit`: a literal typed `sql.Statement` loses the add-`f` fix,
    /// which would give E0910 (design 014).
    pub(crate) plain_fixes: Vec<(usize, u32)>,
    /// The locals that each plain literal with that error names, each with
    /// the outermost closure that would capture it.
    pub(crate) plain_names: HashMap<u32, Vec<(usize, Option<u32>)>>,
    /// E0400 diagnostics on a name that a `for` pattern binds to a copy of
    /// the element, by index into the file's diagnostics, with the
    /// `ForStmt` and the name's span there: the type pass adds how to change
    /// the collection.
    pub(crate) copied: Vec<(usize, u32, Span)>,
    /// Each `ForStmt` over a place, or a method call on one, that the loop's
    /// body can change, or could if its root were declared so: the tail of a
    /// message that asks for that, empty for a root that can change.
    pub(crate) loop_roots: HashMap<u32, String>,
    /// The nodes of each dotted qualifier reported E0155 (`a.b` in
    /// `a.b.f()`, and its base `a`): the type pass leaves them `Unknown`.
    pub(crate) dotted: HashSet<u32>,
    /// Each `NameExpr` that a closure captures: the binding's id and the
    /// outermost closure that captures it (design 025).
    pub(crate) captures: HashMap<u32, (usize, u32)>,
    /// The root `NameExpr` of each method call's receiver that is a
    /// captured `var`, `mut` parameter or `mut self`, with its name: the
    /// type pass reports E0420 when the method takes `mut self`.
    pub(crate) captured_mut: HashMap<u32, String>,
    /// Each use of a module-level function, for E0802 and E0803.
    pub(crate) fn_uses: Vec<FnUse>,
    /// The file has an unknown lower-case value name (E0199): a misspelt
    /// call may be why a helper looks unused.
    pub(crate) unresolved: bool,
    /// Each `NameExpr` naming a prelude numeric type as a call's callee:
    /// the conversion `T(value)` to that type (DOC-SPEC 4, design 050).
    pub(crate) conversions: HashMap<u32, crate::types::Prim>,
    /// Each local's name and the byte range where it is visible, from its
    /// name to the end of its scope: a fix the type pass writes must not
    /// start with a name a local hides (decision SG-11).
    pub(crate) local_ranges: Vec<(String, u32, u32)>,
}

impl Resolved {
    /// Whether a local named `name` is visible at byte offset `at`.
    pub(crate) fn local_visible(&self, name: &str, at: u32) -> bool {
        self.local_ranges
            .iter()
            .any(|(n, lo, hi)| n == name && *lo <= at && at < *hi)
    }
}

/// A use of a module-level function.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FnUse {
    /// The declaring file and `FnDecl`.
    pub(crate) unit: usize,
    pub(crate) node: u32,
    /// Where it is used, in the walked file.
    pub(crate) span: Span,
    /// The outermost function holding the use, in the walked file: a
    /// top-level `fn` or a method. `None` outside any function.
    pub(crate) from: Option<u32>,
    /// Another diagnostic (E0197, E0801, E0821) already reports the use.
    pub(crate) reported: bool,
    /// The whole value of `let _ = f`: dropped, so not a call.
    pub(crate) discard: bool,
}

/// The title of E0163's add-`f` fix, which `types::check_file` removes
/// from a literal typed `sql.Statement` (design 014).
pub(crate) const EMBED_FIX: &str = "embed the values with an `f` literal";

/// What a type used as a value is, for E0199's message (design 013).
enum AsValue {
    /// `hidden` names the module when `.of` is not exported (VA-8).
    Refinement {
        int: bool,
        generic: bool,
        hidden: Option<String>,
    },
    /// `hidden` names the module when the variants are not exported.
    Sum {
        first: String,
        fields: bool,
        hidden: Option<String>,
    },
    /// An interface of the prelude or std, or with `package` a package's.
    Interface {
        package: bool,
    },
    /// A numeric prelude type, as in `Int(x)`.
    Numeric,
    Char,
    Param,
    Other,
}

/// What prelude type `name` is.
fn prelude_kind(name: &str) -> AsValue {
    if std_lib::PRELUDE_REFINEMENTS.contains(&name) {
        return AsValue::Refinement {
            int: true,
            generic: false,
            hidden: None,
        };
    }
    if let Some(&(_, first, fields)) = std_lib::PRELUDE_SUMS.iter().find(|s| s.0 == name) {
        return AsValue::Sum {
            first: first.to_string(),
            fields,
            hidden: None,
        };
    }
    if std_lib::PRELUDE_INTERFACES.contains(&name) {
        return AsValue::Interface { package: false };
    }
    if crate::types::Prim::from_name(name).is_some_and(|p| p.is_int() || p.is_float()) {
        return AsValue::Numeric;
    }
    if name == "Char" {
        return AsValue::Char;
    }
    AsValue::Other
}

/// Why a place cannot change (E0400).
#[derive(Clone, Debug)]
pub(crate) struct Frozen {
    pub(crate) name: String,
    pub(crate) why: String,
    /// The `ForStmt` whose pattern binds the name to a copy of the element.
    pub(crate) copied: Option<u32>,
    /// The binding or item, when it is in this file.
    pub(crate) related: Option<Span>,
}

impl Frozen {
    /// Why, and what could change instead. For a copy of an element that is
    /// the type pass's to add: a `var` would lose the change too.
    pub(crate) fn reason(&self) -> String {
        match self.copied {
            Some(_) => self.why.clone(),
            None => format!("{}; only a `var` or a `mut` parameter can", self.why),
        }
    }
}

/// Where a pattern's names go once the pattern is read.
#[derive(Clone, Copy, PartialEq, Eq)]
enum When {
    /// Into the current scope now (match arms, lambda patterns).
    Now,
    /// Held until the given node is left or its body is entered.
    Later(u32),
}

/// What a member `m.x` must be.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Want {
    Value,
    Type,
    Ctor,
    /// A constructor, else a type (decision N-22).
    CtorOrType,
    /// A type, else a constructor: the base of a path, as `m.T` in `m.T.f`.
    TypeOrCtor,
}

/// A `name-function-deprecated` whose inline fix gets its import edits
/// after the walk, when every import's uses are counted.
struct Inline {
    at: usize,
    planned: inline::Planned,
    title: String,
    /// The imports the fix adds: (path, name it binds).
    adds: Vec<(String, String)>,
    /// The import the deprecated path was written through.
    qualifier: Option<String>,
    /// The imports of the file the inlined text goes through.
    through: Vec<String>,
}

/// The package-wide context of one file's walk.
pub(crate) struct Context<'b> {
    pub(crate) pkg: &'b Package,
    pub(crate) tables: &'b [ItemTable],
    pub(crate) deps: &'b Deprecations,
    /// The most segments in any of the package's module paths
    /// ([`Package::deepest_path`]).
    pub(crate) deepest: usize,
}

struct Walk<'a, 'b> {
    ast: &'b Ast<'a>,
    unit: usize,
    module: usize,
    table: &'b ItemTable,
    tables: &'b [ItemTable],
    pkg: &'b Package,
    deps: &'b Deprecations,
    imports: &'b mut FileImports,
    out: &'b mut Vec<Diagnostic>,
    bindings: Vec<Binding>,
    /// Each open scope's bindings.
    scopes: Vec<Vec<usize>>,
    visible: HashMap<String, Vec<usize>>,
    /// Bindings waiting for their scope, by the node that owns them.
    pending: HashMap<u32, Vec<usize>>,
    /// Open nodes, innermost last.
    open: Vec<u32>,
    ensures: usize,
    unknown_reported: HashSet<String>,
    /// Type parameters of the open items, by owning node.
    tparams: Vec<(u32, Vec<String>)>,
    /// This file is a test file (DOC-SPEC 12).
    in_test: bool,
    /// Unresolved upper-case names and every span they were used at.
    unknown_upper: Vec<(String, Vec<(Span, Want)>)>,
    /// Index into `unknown_upper` by name.
    unknown_upper_at: HashMap<String, usize>,
    /// The names of `unknown_upper` that own an item.
    unknown_owners: HashSet<String>,
    /// For an unresolved upper-case name, the imports a local hides at one
    /// of its value uses: qualifying through one there would name the
    /// local (design 615).
    upper_hidden: HashMap<String, HashSet<String>>,
    /// E0170 diagnostics whose fix is settled after the walk.
    renamed: Vec<Inline>,
    res: Resolved,
    /// The open closures' nodes, outermost first.
    lambda_nodes: Vec<u32>,
    /// The most segments in any module path this file can name: a package
    /// module, an import, or `std.<m>`.
    max_depth: usize,
}

/// Runs the scope walk over one file.
pub(crate) fn check_file(
    ast: &Ast<'_>,
    unit: usize,
    module: usize,
    cx: &Context<'_>,
    imports: &mut FileImports,
    out: &mut Vec<Diagnostic>,
) -> Resolved {
    let Some(table) = cx.tables.get(module) else {
        return Resolved::default();
    };
    let max_depth = (imports.list.iter())
        .map(|imp| imp.path.split('.').count())
        .fold(cx.deepest.max(2), usize::max);
    let mut w = Walk {
        ast,
        unit,
        module,
        table,
        tables: cx.tables,
        pkg: cx.pkg,
        deps: cx.deps,
        imports,
        out,
        bindings: Vec::new(),
        scopes: Vec::new(),
        visible: HashMap::new(),
        pending: HashMap::new(),
        open: Vec::new(),
        ensures: 0,
        unknown_reported: HashSet::new(),
        tparams: Vec::new(),
        in_test: cx.pkg.is_test(unit),
        unknown_upper: Vec::new(),
        unknown_upper_at: HashMap::new(),
        unknown_owners: HashSet::new(),
        upper_hidden: HashMap::new(),
        renamed: Vec::new(),
        res: Resolved::default(),
        lambda_nodes: Vec::new(),
        max_depth,
    };
    // A stale `deprecated use` clause in `impl I for T` has only its
    // `syntax-attribute-spelling-stale` (decision MD-1): its path is not
    // resolved, so no E0199 joins it.
    let mut skipped: Option<u32> = None;
    for ev in ast.tree().preorder() {
        match ev {
            WalkEvent::Enter(n) => {
                if skipped.is_none() && w.rejected_clause(n) {
                    skipped = Some(n);
                }
                if skipped.is_none() {
                    w.enter(n);
                }
                w.open.push(n);
            }
            WalkEvent::Leave(n) => {
                w.open.pop();
                if skipped == Some(n) {
                    skipped = None;
                } else if skipped.is_none() {
                    w.leave(n);
                }
            }
            WalkEvent::Token(_) => {}
        }
    }
    while !w.scopes.is_empty() {
        w.pop_scope(u32::MAX);
    }
    w.report_unknown_upper();
    w.settle_renames();
    w.res
}

/// The items that declare type parameters.
fn has_type_params(k: SyntaxKind) -> bool {
    matches!(
        k,
        SyntaxKind::TypeDecl
            | SyntaxKind::InterfaceDecl
            | SyntaxKind::ImplDecl
            | SyntaxKind::FnDecl
            | SyntaxKind::FnSig
    )
}

fn opens_scope(k: SyntaxKind) -> bool {
    matches!(
        k,
        SyntaxKind::FnDecl
            | SyntaxKind::LawDecl
            | SyntaxKind::Lambda
            | SyntaxKind::MatchArm
            | SyntaxKind::SelectArm
            | SyntaxKind::Block
    )
}

impl Walk<'_, '_> {
    fn parent(&self) -> Option<u32> {
        self.open.last().copied()
    }

    /// Whether type node `n`, naming `name`, is the prelude `Test` as the
    /// target of an `impl` (the impl's last type). Its E0231 is the one
    /// cause there, so E0800 is not added: declaring a type of one's own
    /// clears it in any file, and moving it to a test file would not
    /// (decision PR-2).
    fn prelude_test_impl(&self, n: u32, name: &str) -> bool {
        name == "Test"
            && !self.table.types.contains_key(name)
            && self.parent().is_some_and(|p| {
                self.ast.kind(p) == Some(SyntaxKind::ImplDecl) && self.ast.impl_target(p) == Some(n)
            })
    }

    /// `Self` as type node `n` outside an item that names its type, an
    /// interface or an `impl`, where it names no type (decision SF-1): one `name-type-unknown` per item, at
    /// its first such `Self`. The checker types it as unknown, so its uses
    /// add nothing. A foreign function reports its own
    /// `foreign-signature-type-invalid` instead.
    fn misplaced_self_type(&mut self, n: u32) {
        let Some(at) = self.ast.self_type(n) else {
            return;
        };
        // In an `impl` line the target (its last type) is what gives `Self`
        // its meaning, so `Self` may not be in it or be the interface
        // itself; in the interface's type arguments it names the target,
        // `impl Conv<Self> for T`.
        let allowed = self
            .open
            .iter()
            .enumerate()
            .any(|(i, &o)| match self.ast.kind(o) {
                Some(SyntaxKind::ForeignDecl | SyntaxKind::InterfaceDecl) => true,
                Some(SyntaxKind::FnDecl | SyntaxKind::ConstDecl) => self.ast.owner(o).is_some(),
                Some(SyntaxKind::ImplDecl) => {
                    let child = self.open.get(i + 1).copied().unwrap_or(n);
                    child != n && self.ast.impl_target(o) != Some(child)
                }
                _ => false,
            });
        if allowed {
            return;
        }
        // The open nodes start at the file's root; the next one is the item.
        let item = self.open.get(1).copied().unwrap_or(n);
        if !self.unknown_reported.insert(format!("Self:{item}")) {
            return;
        }
        self.out.push(Diagnostic::error(
            "name-type-unknown",
            self.ast.token_span(at),
            "`Self` names a type only in a method, as in `fn Order.total(self)`, or in an interface: name the type".to_string(),
        ));
    }

    /// Whether `node` is the callee of the `CallExpr` it sits in.
    fn is_callee(&self, node: u32) -> bool {
        self.parent().is_some_and(|p| {
            self.ast.kind(p) == Some(SyntaxKind::CallExpr) && self.ast.nodes(p).next() == Some(node)
        })
    }

    /// Opens the type parameters that `decl` lists, until item `n` ends.
    fn open_type_params(&mut self, n: u32, decl: u32) {
        let mut names: Vec<String> = Vec::new();
        let params = self.ast.node_of(decl, SyntaxKind::TypeParams);
        let mut instance = self.owner_instance(decl);
        for t in params
            .into_iter()
            .flat_map(|tp| self.ast.nodes(tp))
            .filter_map(|p| self.ast.upper(p))
        {
            let name = self.ast.text(t).to_string();
            if !self.table.names_type(&name) || self.ast.kind(decl) != Some(SyntaxKind::Owner) {
                self.type_param_clash(t, &name, &names);
            } else if let Some(message) = instance.take() {
                self.out.push(Diagnostic::error(
                    "name-shadowing-forbidden",
                    self.ast.token_span(t),
                    message,
                ));
            }
            names.push(name);
        }
        self.tparams.push((n, names));
    }

    /// What an `Owner` that lists a type where a parameter goes is told, as
    /// in `fn Box<Int>.c(self)`: it reads as one instance of the type.
    fn owner_instance(&self, owner: u32) -> Option<String> {
        if self.ast.kind(owner) != Some(SyntaxKind::Owner) {
            return None;
        }
        let ty = self.ast.text(self.ast.upper(owner)?);
        let params = self.ast.node_of(owner, SyntaxKind::TypeParams)?;
        let param = self
            .ast
            .nodes(params)
            .filter_map(|p| self.ast.upper(p))
            .map(|t| self.ast.text(t))
            .find(|n| self.table.names_type(n))?;
        let shown = self.ast.one_line(self.ast.span(owner));
        Some(format!(
            "`{param}` is a type, and an owner lists the type parameters of `{ty}`: a method belongs to every `{ty}`, not to `{shown}` alone; name the parameter, as in `T`"
        ))
    }

    /// Resolves the type an `Owner` names. A type that exists but takes no
    /// item here is the type pass's `type-method-misplaced`.
    fn owner(&mut self, owner: u32) {
        let Some(t) = self.ast.upper(owner) else {
            return;
        };
        let name = self.ast.text(t);
        match self.ast.qualifier(owner) {
            Some(q) => {
                let known = matches!(self.import_target(self.ast.text(q)), Some(Target::Module(m))
                    if self.tables.get(m).is_some_and(|tb| tb.types.contains_key(name)));
                if self.use_qualifier(q) && !known {
                    self.member(q, t, Want::Type);
                }
            }
            None if !self.type_known(name) => {
                self.unknown_owners.insert(name.to_string());
                self.unknown_upper(t, Want::Type);
            }
            None => {
                // The owner is no use of a deprecated type.
                if let Some(&it) = self.table.types.get(name) {
                    self.test_item(&it, name, self.ast.token_span(t));
                }
            }
        }
    }

    fn enter(&mut self, n: u32) {
        let Some(kind) = self.ast.kind(n) else { return };
        if opens_scope(kind) {
            self.scopes.push(Vec::new());
        }
        // An owner's parameters are in scope for the whole item.
        if let Some(owner) = self.ast.owner(n) {
            self.owner(owner);
            self.open_type_params(n, owner);
        }
        if has_type_params(kind) {
            self.open_type_params(n, n);
        }
        if let Some(arm) = self.parent()
            && self.ast.kind(arm) == Some(SyntaxKind::SelectArm)
            && self.ast.nodes(arm).last() == Some(n)
            && !matches!(
                kind,
                SyntaxKind::BindPat | SyntaxKind::WildcardPat | SyntaxKind::SelectGuard
            )
            && let Some(ids) = self.pending.remove(&arm)
        {
            self.activate_all(ids);
        }
        match kind {
            SyntaxKind::Block => {
                // A loop body sees the loop pattern; a guard's else block
                // sees the error name.
                if let Some(p) = self.parent() {
                    let key = match self.ast.kind(p) {
                        Some(SyntaxKind::ForStmt | SyntaxKind::WhileLetStmt) => Some(p),
                        Some(SyntaxKind::GuardStmt) => self.ast.node_of(p, SyntaxKind::GuardElse),
                        _ => None,
                    };
                    if let Some(ids) = key.and_then(|k| self.pending.remove(&k)) {
                        self.activate_all(ids);
                    }
                }
            }
            SyntaxKind::ParamList => {
                if self.parent().is_some_and(|p| {
                    matches!(
                        self.ast.kind(p),
                        Some(SyntaxKind::FnSig | SyntaxKind::ForeignDecl)
                    )
                }) {
                    self.signature_repeats(n);
                }
            }
            SyntaxKind::Param => {
                let owner = self.open.iter().rev().nth(1).copied().filter(|&g| {
                    matches!(
                        self.ast.kind(g),
                        Some(SyntaxKind::FnDecl | SyntaxKind::LawDecl)
                    )
                });
                if let (Some(form), Some(t)) = (owner, self.ast.lower(n)) {
                    let mutable = self.ast.has_keyword(n, Keyword::Mut);
                    self.declare_param(n, t, mutable, form);
                }
            }
            SyntaxKind::LamParam => {
                if let Some(t) = self.ast.lower(n) {
                    let mutable = self.ast.has_keyword(n, Keyword::Mut);
                    let form = self.lambda_nodes.last().copied().unwrap_or(n);
                    self.declare_param(n, t, mutable, form);
                }
            }
            SyntaxKind::Lambda => {
                self.lambda_nodes.push(n);
            }
            SyntaxKind::BindPat => {
                if let Some(t) = self.ast.lower(n) {
                    let fix = self.pattern_fix(t);
                    let whole = self
                        .parent()
                        .filter(|&p| self.ast.kind(p) == Some(SyntaxKind::LetStmt))
                        .and_then(|p| self.ast.nodes(p).last());
                    self.declare_pattern(n, t, fix, whole);
                }
            }
            SyntaxKind::IsPat => {
                if let Some(t) = self.ast.lower(n) {
                    self.declare_pattern(n, t, Fix::None, None);
                }
            }
            // The clause of a type is over its fields: `result` and `old`
            // mean nothing there (DOC-SPEC 12, "Type invariants").
            SyntaxKind::Clause if self.in_type_decl() => self.open_fields(),
            SyntaxKind::Clause if self.ast.has_keyword(n, Keyword::Ensures) => {
                self.ensures += 1;
            }
            SyntaxKind::NameExpr if self.res.dotted.contains(&n) => {}
            SyntaxKind::NameExpr => {
                if let Some(t) = self.ast.lower(n) {
                    self.use_name(n, t);
                } else if self.ast.has_keyword(n, Keyword::SelfValue) {
                    self.self_in_type(n);
                } else if let Some(t) = self.ast.upper(n) {
                    let name = self.ast.text(t);
                    // A name that is a constructor is a value; one that is
                    // only a type is not (decision VA-1).
                    let ctor = self.ctor_known(name);
                    self.test_upper(t, name, true);
                    if !ctor && !self.type_known(name) {
                        self.unknown_upper(t, Want::CtorOrType);
                    } else if !ctor && !self.is_field_base(n) {
                        let what = self.local_kind(name);
                        let conversion = matches!(what, AsValue::Numeric | AsValue::Char)
                            .then(|| crate::types::Prim::from_name(name))
                            .flatten()
                            .filter(|_| self.is_callee(n));
                        match conversion {
                            Some(p) => {
                                self.res.conversions.insert(n, p);
                            }
                            None => self.type_as_value(n, name.to_string(), what),
                        }
                    }
                }
            }
            SyntaxKind::PathType | SyntaxKind::CtorPat => {
                let want = if kind == SyntaxKind::PathType {
                    Want::Type
                } else {
                    Want::Ctor
                };
                match (self.ast.qualifier(n), self.ast.upper(n)) {
                    (Some(q), Some(t)) => {
                        if self.use_qualifier(q) {
                            self.member(q, t, want);
                        }
                    }
                    (Some(q), None) => {
                        self.use_qualifier(q);
                    }
                    (None, Some(t)) => {
                        let name = self.ast.text(t);
                        let known = match want {
                            Want::Type => self.type_known(name),
                            _ => self.ctor_known(name),
                        };
                        if !known {
                            self.unknown_upper(t, want);
                        } else if !self.prelude_test_impl(n, name) {
                            self.test_upper(t, name, want != Want::Type);
                        }
                    }
                    (None, None) if want == Want::Type => self.misplaced_self_type(n),
                    (None, None) => {}
                }
            }
            SyntaxKind::TypeParam => {
                for b in self.ast.bounds(n) {
                    let t = b.name;
                    match b.qual {
                        Some(q) => {
                            if self.use_qualifier(q) {
                                self.member(q, t, Want::Type);
                            }
                        }
                        // `T: Self` is the checker's E0199 (decision GN-29).
                        None if self.ast.text(t) == "Self" => {}
                        None if !self.type_known(self.ast.text(t)) => {
                            self.unknown_upper(t, Want::Type);
                        }
                        // A test-file interface as a bound (E0801).
                        None => self.test_upper(t, self.ast.text(t), false),
                    }
                }
            }
            SyntaxKind::FieldExpr if self.res.dotted.contains(&n) => {}
            SyntaxKind::FieldExpr => {
                if !self.dotted_qualifier(n) {
                    self.field_expr(n);
                }
            }
            SyntaxKind::FnPath => {
                // A stale clause's path: only its qualifier counts, as a use.
                if let Some(t) = self.ast.qualifier(n) {
                    self.use_qualifier(t);
                }
            }
            SyntaxKind::StringLit => self.plain_literal(n),
            _ => {}
        }
    }

    fn leave(&mut self, n: u32) {
        let Some(kind) = self.ast.kind(n) else { return };
        match kind {
            SyntaxKind::LetStmt | SyntaxKind::GuardStmt => {
                if let Some(ids) = self.pending.remove(&n) {
                    self.activate_all(ids);
                }
            }
            SyntaxKind::VarStmt => {
                if let Some(t) = self.ast.lower(n) {
                    let span = self.ast.token_span(t);
                    let var_start = self.ast.span(n).start;
                    let fix = Fix::Review(
                        Span::new(var_start as usize, span.end as usize),
                        "let _".into(),
                    );
                    let id = self.new_binding(n, t, false, fix, n);
                    if let Some(b) = self.bindings.get_mut(id) {
                        b.mutable = true;
                        b.whole = self.ast.nodes(n).last();
                    }
                    self.activate(id);
                }
            }
            SyntaxKind::Lambda => {
                self.lambda_nodes.pop();
            }
            SyntaxKind::CallExpr => self.method_receiver(n),
            SyntaxKind::ForStmt => {
                if let Some(root) = self.loop_root(n) {
                    self.res.loop_roots.insert(n, root);
                }
            }
            SyntaxKind::AssignStmt => {
                if let Some(place) = self.ast.nodes(n).next() {
                    self.check_place(place, true);
                }
            }
            SyntaxKind::Arg if self.ast.has_keyword(n, Keyword::Mut) => {
                if let Some(e) = self.ast.nodes(n).next() {
                    let before = self.out.len();
                    self.check_place(e, false);
                    if self.out.len() > before {
                        self.res.bad_mut_args.insert(n);
                    }
                }
            }
            SyntaxKind::Clause if self.in_type_decl() => self.pop_scope(self.ast.span(n).end),
            SyntaxKind::Clause if self.ast.has_keyword(n, Keyword::Ensures) => {
                self.ensures = self.ensures.saturating_sub(1);
            }
            _ => {}
        }
        while self.tparams.last().is_some_and(|(o, _)| *o == n) {
            self.tparams.pop();
        }
        if opens_scope(kind) {
            self.pop_scope(self.ast.span(n).end);
        }
    }

    fn new_binding(&mut self, node: u32, t: u32, param: bool, fix: Fix, form: u32) -> usize {
        self.bindings.push(Binding {
            form,
            name: self.ast.text(t).to_string(),
            span: self.ast.token_span(t),
            param,
            used: false,
            fix,
            mutable: false,
            whole: None,
            twin: false,
            depth: self.lambda_nodes.len(),
            level: 0,
            rebound: false,
        });
        let id = self.bindings.len() - 1;
        self.res.binds.insert(node, id);
        id
    }

    /// Declares a parameter of `form`, its `FnDecl`, `LawDecl` or `Lambda`.
    fn declare_param(&mut self, node: u32, t: u32, mutable: bool, form: u32) {
        let id = self.new_binding(node, t, true, Fix::None, form);
        if let Some(b) = self.bindings.get_mut(id) {
            b.mutable = mutable;
        }
        self.activate(id);
    }

    /// Whether the innermost open node is a type declaration.
    fn in_type_decl(&self) -> bool {
        self.parent()
            .is_some_and(|p| self.ast.kind(p) == Some(SyntaxKind::TypeDecl))
    }

    /// `name-value-unknown` for `self`, node `n`, in the clause of a type: the
    /// value has no name there, only its fields do.
    fn self_in_type(&mut self, n: u32) {
        let in_type = (self.open.iter()).any(|&o| self.ast.kind(o) == Some(SyntaxKind::TypeDecl));
        if in_type {
            self.out.push(Diagnostic::error(
                "name-value-unknown",
                self.ast.span(n),
                "`self` names no value in a type's `ensures`: write the field alone, `low` for `self.low`"
                    .to_string(),
            ));
        }
    }

    /// Opens a scope that holds the fields of the open type declaration, for
    /// its clause. Of a field declared twice, the first one stands.
    fn open_fields(&mut self) {
        self.scopes.push(Vec::new());
        let Some(form) = self.parent() else { return };
        let Some(record) = self.ast.node_of(form, SyntaxKind::RecordDef) else {
            return;
        };
        let mut seen: HashSet<&str> = HashSet::new();
        for f in self.ast.nodes(record) {
            if let Some(t) = self.ast.lower(f)
                && seen.insert(self.ast.text(t))
            {
                self.declare_param(f, t, false, form);
            }
        }
    }

    /// When a pattern's name enters scope, by the nearest enclosing binding
    /// form.
    fn when(&self) -> When {
        for &n in self.open.iter().rev() {
            match self.ast.kind(n) {
                Some(SyntaxKind::MatchArm | SyntaxKind::LamParam) => return When::Now,
                // A select arm's channel expression and guard run before
                // anything is bound: the name is seen by the body only.
                Some(SyntaxKind::SelectArm) => return When::Later(n),
                Some(
                    SyntaxKind::LetStmt
                    | SyntaxKind::ForStmt
                    | SyntaxKind::WhileLetStmt
                    | SyntaxKind::GuardStmt
                    | SyntaxKind::GuardElse,
                ) => return When::Later(n),
                _ => {}
            }
        }
        When::Now
    }

    /// The binding form a pattern name at `node` belongs to: the nearest
    /// enclosing statement or arm, or the closure whose parameter holds
    /// it (design 615, SG-3).
    fn pattern_form(&self, node: u32) -> u32 {
        for &n in self.open.iter().rev() {
            match self.ast.kind(n) {
                Some(SyntaxKind::LamParam) => {
                    return self.lambda_nodes.last().copied().unwrap_or(n);
                }
                Some(
                    SyntaxKind::MatchArm
                    | SyntaxKind::SelectArm
                    | SyntaxKind::LetStmt
                    | SyntaxKind::ForStmt
                    | SyntaxKind::WhileLetStmt
                    | SyntaxKind::GuardStmt
                    | SyntaxKind::GuardElse,
                ) => return n,
                _ => {}
            }
        }
        node
    }

    fn declare_pattern(&mut self, node: u32, t: u32, fix: Fix, whole: Option<u32>) {
        let form = self.pattern_form(node);
        let id = self.new_binding(node, t, false, fix, form);
        if let Some(b) = self.bindings.get_mut(id) {
            b.whole = whole;
        }
        match self.when() {
            When::Now => self.activate(id),
            When::Later(n) => self.pending.entry(n).or_default().push(id),
        }
    }

    /// The E0161 fix for the name `t` of the `BindPat` being entered
    /// (design 006).
    fn pattern_fix(&self, t: u32) -> Fix {
        let span = self.ast.token_span(t);
        let name = self.ast.text(t);
        let parent = self.open.last().copied();
        match parent.and_then(|p| self.ast.kind(p)) {
            // `let x = e` binds the whole value: review until types exist
            // (decision N-15).
            Some(SyntaxKind::LetStmt) => Fix::Review(span, "_".into()),
            Some(SyntaxKind::GuardElse) => Fix::Safe(span, "_".into()),
            Some(SyntaxKind::SubPatList) => {
                let Some(list) = parent else { return Fix::None };
                // Two or more elements, or a `..`, is the field form.
                let field_form = self.ast.nodes(list).count() > 1;
                if field_form {
                    return Fix::Safe(span, format!("{name}: _"));
                }
                let ctor = self.open.iter().rev().nth(1).copied();
                match ctor.and_then(|c| self.field_count(c)) {
                    Some(1) => Fix::Safe(span, "_".into()),
                    Some(_) => Fix::Safe(span, format!("{name}: _")),
                    None => Fix::None,
                }
            }
            _ => Fix::Safe(span, "_".into()),
        }
    }

    /// The field count of the constructor a `CtorPat` names, when known:
    /// always, except for a dependency's (decision N-18).
    fn field_count(&self, ctor_pat: u32) -> Option<usize> {
        let name = self.ast.text(self.ast.upper(ctor_pat)?);
        match self.ast.qualifier(ctor_pat) {
            Some(q) => {
                let imp = self.imports.by_name.get(self.ast.text(q))?;
                match self.imports.list.get(*imp)?.target {
                    Target::Module(m) => self.tables.get(m)?.ctors.get(name).map(|c| c.fields),
                    Target::Std(sm) => sm.ctors.iter().find(|(c, _)| *c == name).map(|&(_, k)| k),
                    Target::Dependency | Target::Unknown => None,
                }
            }
            None => self
                .table
                .ctors
                .get(name)
                .map(|c| c.fields)
                .or_else(|| std_lib::prelude_ctor(name)),
        }
    }

    fn activate_all(&mut self, ids: Vec<usize>) {
        for id in ids {
            self.activate(id);
        }
    }

    /// Whether `form` is a statement binding (`let`, `var`, a guard's
    /// pattern) rather than a header one, which belongs to the enclosing
    /// scope (design 629, SG-10).
    fn statement_form(&self, form: u32) -> bool {
        matches!(
            self.ast.kind(form),
            Some(SyntaxKind::LetStmt | SyntaxKind::VarStmt | SyntaxKind::GuardStmt)
        )
    }

    /// Adds a binding to the innermost scope, where it hides any other
    /// meaning of its name (DOC-SPEC 7). Reports E0160 and drops it when
    /// its own binding form already bound the name; reports E0160 and keeps
    /// it when a statement binding rebinds a name a statement binding of
    /// the same block holds (design 629).
    fn activate(&mut self, id: usize) {
        let Some(b) = self.bindings.get(id) else {
            return;
        };
        let (name, span, form) = (b.name.clone(), b.span, b.form);
        let hidden = self
            .visible
            .get(&name)
            .and_then(|v| v.last().copied())
            .and_then(|e| Some((e, self.bindings.get(e)?)));
        let earlier = hidden
            .filter(|(_, b)| b.form == form)
            .map(|(e, b)| (e, b.span));
        let same_block = hidden
            .filter(|(_, b)| b.level == self.scopes.len() && self.statement_form(b.form))
            .map(|(e, b)| (e, b.span))
            .filter(|_| self.statement_form(form));
        if let Some((kept, first)) = earlier {
            let list = matches!(
                self.ast.kind(form),
                Some(SyntaxKind::FnDecl | SyntaxKind::LawDecl | SyntaxKind::Lambda)
            );
            let what = if list { "parameter list" } else { "pattern" };
            let mut d = Diagnostic::error(
                "name-shadowing-forbidden",
                span,
                format!("`{name}` is bound twice in this {what}"),
            );
            d.related.push(Related {
                span: first,
                message: format!("`{name}` is bound here"),
            });
            self.out.push(d);
            // Dropped: later uses resolve to the earlier binding, which is
            // marked so the type pass leaves them untyped, and the dropped
            // one is never reported unused.
            if let Some(b) = self.bindings.get_mut(kept) {
                b.twin = true;
            }
            return;
        }
        if let Some((before, first)) = same_block {
            let mut d = Diagnostic::error(
                "name-shadowing-forbidden",
                span,
                format!("`{name}` is already bound in this block"),
            );
            d.related.push(Related {
                span: first,
                message: format!("`{name}` is bound here"),
            });
            self.out.push(d);
            // Kept: the new binding hides the earlier one, which is still
            // E0161 if never read (DOC-SPEC 7).
            if let Some(b) = self.bindings.get_mut(before) {
                b.rebound = true;
            }
        }
        let level = self.scopes.len();
        if let Some(b) = self.bindings.get_mut(id) {
            b.level = level;
        }
        if let Some(scope) = self.scopes.last_mut() {
            scope.push(id);
        }
        self.visible.entry(name).or_default().push(id);
    }

    /// Closes the innermost scope, which ends at byte offset `end`.
    fn pop_scope(&mut self, end: u32) {
        let Some(ids) = self.scopes.pop() else { return };
        for id in ids.into_iter().rev() {
            let Some(b) = self.bindings.get(id) else {
                continue;
            };
            self.res
                .local_ranges
                .push((b.name.clone(), b.span.start, end));
            if let Some(v) = self.visible.get_mut(&b.name) {
                v.pop();
            }
            if b.param || b.used {
                continue;
            }
            // A leading `_` silences nothing in AGL, unlike Rust (#861).
            let underscored = b.name.len() > 1 && b.name.starts_with('_');
            let message = if underscored {
                format!(
                    "`{}` is never used: a leading `_` does not mark a binding unused, \
                     only `_` alone does",
                    b.name
                )
            } else {
                format!("`{}` is never used", b.name)
            };
            let d = Diagnostic::error("name-binding-unused", b.span, message);
            let d = match &b.fix {
                Fix::None => d,
                Fix::Safe(s, r) => d.with_fix(
                    format!("replace with `{r}`"),
                    if b.rebound {
                        Applicability::Review
                    } else {
                        Applicability::Safe
                    },
                    vec![Edit {
                        span: *s,
                        replace: r.clone(),
                    }],
                ),
                Fix::Review(s, r) => d.with_fix(
                    format!("replace with `{r}`"),
                    Applicability::Review,
                    vec![Edit {
                        span: *s,
                        replace: r.clone(),
                    }],
                ),
            };
            if let Some(value) = b.whole.filter(|_| !b.rebound) {
                self.res.wholes.push((self.out.len(), value, underscored));
            }
            self.out.push(d);
        }
    }

    /// Resolves a value name: a binding, an item, or an import.
    fn resolves(&mut self, n: u32, name: &str) -> bool {
        // A binding named `result` or `old` keeps its meaning inside
        // `ensures` (decision OL-2): it is looked up first.
        if let Some(&id) = self.visible.get(name).and_then(|v| v.last()) {
            if let Some(b) = self.bindings.get_mut(id) {
                b.used = true;
                if let Some(&lam) = self.lambda_nodes.get(b.depth) {
                    self.res.captures.insert(n, (id, lam));
                }
            }
            self.res.locals.insert(n, id);
            return true;
        }
        if self.ensures > 0 && matches!(name, "result" | "old") {
            return true;
        }
        self.table.lower.contains_key(name) || self.imports.use_name(name)
    }

    fn use_name(&mut self, n: u32, t: u32) {
        let name = self.ast.text(t);
        // The name's binding has a twin dropped for E0160, which may be the
        // one meant: that diagnostic is the one report.
        let shadowed = self
            .visible
            .get(name)
            .and_then(|v| v.last())
            .and_then(|&id| self.bindings.get(id))
            .is_some_and(|b| b.twin);
        if shadowed {
            self.res.shadowed.insert(n);
        }
        if !self.resolves(n, name) {
            // A misspelt value may be a call to a helper (E0803 waits);
            // an idiom such as `assert_eq` cannot be.
            if !IDIOMS.iter().any(|(w, _, _)| *w == name) {
                self.res.unresolved = true;
            }
            self.unknown(t);
            return;
        }
        let is_local = self.visible.get(name).is_some_and(|v| !v.is_empty());
        if !is_local && let Some(&it) = self.table.lower.get(name) {
            self.test_item(&it, name, self.ast.token_span(t));
            let reported = self.pkg.test_use(self.unit, it.unit).is_some();
            let discard = self.parent().is_some_and(|p| {
                self.ast.kind(p) == Some(SyntaxKind::LetStmt)
                    && self.ast.node_of(p, SyntaxKind::WildcardPat).is_some()
            });
            self.fn_use(&it, self.ast.token_span(t), reported, discard);
        }
        let is_fn = self
            .table
            .lower
            .get(name)
            .is_some_and(|i| i.kind == ItemKind::Fn);
        if !is_local && is_fn {
            let key = (self.module, None, name.to_string());
            self.deprecated_use(&key, n, self.ast.token_span(t));
        }
    }

    /// Marks the import `t` names used, or reports E0199. Says whether `t`
    /// is an import.
    fn use_qualifier(&mut self, t: u32) -> bool {
        let name = self.ast.text(t);
        if self.imports.use_name(name) {
            return true;
        }
        self.unknown(t);
        false
    }

    /// E0160 for a name repeated in the parameter list `list` of a
    /// signature, which binds nothing but is still one list (design 615,
    /// SG-6).
    fn signature_repeats(&mut self, list: u32) {
        let mut seen: HashMap<&str, Span> = HashMap::new();
        for t in self.ast.nodes(list).filter_map(|p| self.ast.lower(p)) {
            let name = self.ast.text(t);
            let span = self.ast.token_span(t);
            match seen.get(name) {
                Some(&first) => {
                    let mut d = Diagnostic::error(
                        "name-shadowing-forbidden",
                        span,
                        format!("`{name}` is bound twice in this parameter list"),
                    );
                    d.related.push(Related {
                        span: first,
                        message: format!("`{name}` is bound here"),
                    });
                    self.out.push(d);
                }
                None => {
                    seen.insert(name, span);
                }
            }
        }
    }

    /// E0160 when type parameter `name` (token `t`) reuses a type name
    /// visible at its declaration: an enclosing or earlier type parameter,
    /// a type or interface of this module (decision IM-6), or any prelude
    /// name, constructors included (design 615, SG-5). The parameter still
    /// binds, so its uses do not cascade.
    fn type_param_clash(&mut self, t: u32, name: &str, earlier: &[String]) {
        let mut related = None;
        let what = if earlier.iter().any(|p| p == name)
            || self
                .tparams
                .iter()
                .any(|(_, ps)| ps.iter().any(|p| p == name))
        {
            "a type parameter here".to_string()
        } else if let Some(it) = self.table.types.get(name) {
            related = (it.unit == self.unit).then_some(it.span);
            let noun = it.kind.noun();
            let article = if noun.starts_with(['a', 'e', 'i', 'o', 'u']) {
                "an"
            } else {
                "a"
            };
            format!("{article} {noun} of this module")
        } else if crate::types::PRELUDE_IFACES.contains(&name) {
            "a prelude interface".to_string()
        } else if std_lib::PRELUDE_TYPES.contains(&name)
            || std_lib::PRELUDE_REFINEMENTS.contains(&name)
        {
            "a prelude type".to_string()
        } else if std_lib::prelude_ctor(name).is_some() {
            "a prelude constructor".to_string()
        } else {
            return;
        };
        let mut d = Diagnostic::error(
            "name-shadowing-forbidden",
            self.ast.token_span(t),
            format!("`{name}` is already {what}: rename the type parameter"),
        );
        if let Some(span) = related {
            d.related.push(Related {
                span,
                message: format!("`{name}` is declared here"),
            });
        }
        self.out.push(d);
    }

    /// E0801 or E0821 for a use, written `name`, of a test file's item
    /// (`Package::test_use`).
    fn test_item(&mut self, it: &Item, name: &str, span: Span) {
        if let Some(code) = self.pkg.test_use(self.unit, it.unit) {
            self.out
                .push(Diagnostic::error(code, span, test_use_message(code, name)));
        }
    }

    /// Records a use of `it` when it is a function (E0802, E0803).
    fn fn_use(&mut self, it: &Item, span: Span, reported: bool, discard: bool) {
        if it.kind != ItemKind::Fn {
            return;
        }
        let from = self
            .open
            .iter()
            .copied()
            .find(|&o| self.ast.kind(o) == Some(SyntaxKind::FnDecl));
        self.res.fn_uses.push(FnUse {
            unit: it.unit,
            node: it.node,
            span,
            from,
            reported,
            discard,
        });
    }

    /// An unqualified upper-case name `t`: E0801 for a type or constructor
    /// of a test file, E0800 for the prelude `Test` outside test files.
    /// `ctor`: the name may be a constructor.
    fn test_upper(&mut self, t: u32, name: &str, ctor: bool) {
        let span = self.ast.token_span(t);
        if self
            .tparams
            .iter()
            .any(|(_, ps)| ps.iter().any(|p| p == name))
        {
            return;
        }
        let found = if ctor {
            self.table
                .ctors
                .get(name)
                .or_else(|| self.table.types.get(name))
        } else {
            self.table.types.get(name)
        };
        if let Some(&it) = found {
            self.test_item(&it, name, span);
            self.deprecated_type(self.module, name, span);
        } else if name == "Test" && !ctor && !self.in_test {
            self.out.push(Diagnostic::error(
                "test-type-forbidden",
                span,
                "`Test` exists only in test files: a test, or a helper that checks something, belongs in a `_test.agl` file beside this one",
            ));
        }
    }

    /// Whether `name` is a type here: a type parameter in scope, a type of
    /// this module, or a prelude type.
    fn type_known(&self, name: &str) -> bool {
        self.tparams
            .iter()
            .any(|(_, ps)| ps.iter().any(|p| p == name))
            || self.table.types.contains_key(name)
            || self.table.dropped.contains(name)
            || std_lib::PRELUDE_TYPES.contains(&name)
    }

    /// Whether `name` is a constructor of this module or of the prelude.
    fn ctor_known(&self, name: &str) -> bool {
        self.table.ctors.contains_key(name)
            || self.table.dropped.contains(name)
            || std_lib::prelude_ctor(name).is_some()
    }

    /// The import a lower-case name stands for, when it is not a local or
    /// an item.
    fn import_target(&self, name: &str) -> Option<Target> {
        if self.visible.get(name).is_some_and(|v| !v.is_empty())
            || self.table.lower.contains_key(name)
        {
            return None;
        }
        let i = *self.imports.by_name.get(name)?;
        self.imports.list.get(i).map(|imp| imp.target)
    }

    /// E0155 when the `FieldExpr` chain `n` starts with a dotted module
    /// path, as `ledger.accounts.post(e)` (decision PK-4). Runs at the top of
    /// a chain, which the walk enters before its base. Says whether it
    /// reported; the prefix's nodes are then skipped.
    fn dotted_qualifier(&mut self, n: u32) -> bool {
        let ast = self.ast;
        // Only the top of a chain: a parent that has `n` as its base is a
        // `FieldExpr` that already looked.
        let parent = self.open.last().copied();
        if parent.is_some_and(|p| {
            ast.kind(p) == Some(SyntaxKind::FieldExpr) && ast.nodes(p).next() == Some(n)
        }) {
            return false;
        }
        // From the top down to the base: each FieldExpr and its member.
        let mut chain: Vec<(u32, u32)> = Vec::new();
        let mut cur = n;
        while ast.kind(cur) == Some(SyntaxKind::FieldExpr) {
            let (Some(base), Some(member)) = (ast.nodes(cur).next(), ast.tokens(cur).last()) else {
                return false;
            };
            chain.push((cur, member));
            cur = base;
        }
        // `q.x` alone has no dotted qualifier.
        if chain.len() < 2 {
            return false;
        }
        chain.reverse();
        let base = cur;
        let Some(root) = ast
            .lower(base)
            .filter(|_| ast.kind(base) == Some(SyntaxKind::NameExpr))
        else {
            return false;
        };
        let first = ast.text(root);
        if self.visible.get(first).is_some_and(|v| !v.is_empty())
            || self.table.lower.contains_key(first)
        {
            return false;
        }
        // A bound qualifier stands for its import's whole path, so
        // `root.quotes.f()` after `import app as root` spells `app.quotes`.
        // An unbound first segment must be a root: `std`, this package or
        // a handle.
        let bound_path = self
            .imports
            .by_name
            .get(first)
            .and_then(|&i| self.imports.list.get(i))
            .map(|imp| imp.path.clone());
        let package = self.pkg.package_of(self.unit);
        let member = self.pkg.members.get(package);
        let is_root = first == "std"
            || member.is_some_and(|m| m.name == first || m.handles.contains_key(first));
        if bound_path.is_none() && !is_root {
            return false;
        }
        // The lower-case segments of the path, the base first.
        let mut segs = vec![first];
        for &(_, m) in &chain {
            if ast.token(m).map(|t| t.kind) != Some(TokenKind::Lower) {
                break;
            }
            segs.push(ast.text(m));
        }
        // A qualifier is followed by at least one member. No module path is
        // deeper than `max_depth` segments, so the search stops there: the
        // work stays linear in a long chain.
        let longest = segs.len().min(chain.len());
        let deepest = longest.min(self.max_depth);
        let path_of = |k: usize| {
            let rest = segs.get(1..k).unwrap_or_default();
            match &bound_path {
                Some(p) => std::iter::once(p.as_str())
                    .chain(rest.iter().copied())
                    .collect::<Vec<_>>()
                    .join("."),
                None => segs.get(..k).unwrap_or_default().join("."),
            }
        };
        let import_of = |k: usize| {
            let p = path_of(k);
            self.imports.list.iter().position(|imp| imp.path == p)
        };
        let is_module = |k: usize| {
            let p = path_of(k);
            self.pkg.resolve(package, &p).is_some()
                || p.strip_prefix("std.")
                    .is_some_and(|m| !m.contains('.') && std_lib::module(m).is_some())
        };
        // A segment that is an item of the module before it is a member,
        // not a module: `quotes.sub.v` reads the constant `sub` of
        // `app.quotes`, even when `app.quotes.sub` is a module too.
        let is_item = |j: usize| {
            let p = path_of(j);
            let seg = segs.get(j).copied().unwrap_or_default();
            match self.pkg.resolve(package, &p) {
                Some(m) => self
                    .tables
                    .get(m)
                    .is_some_and(|t| t.lower.contains_key(seg)),
                None => p
                    .strip_prefix("std.")
                    .and_then(std_lib::module)
                    .is_some_and(|sm| sm.values.contains(&seg)),
            }
        };
        let item_at = (1..deepest).find(|&j| is_item(j));
        let longest = item_at.unwrap_or(longest);
        let deepest = item_at.unwrap_or(deepest);
        let found = (2..=deepest)
            .rev()
            .find(|&k| import_of(k).is_some())
            .or_else(|| (2..=deepest).rev().find(|&k| is_module(k)));
        // A dependency's modules are not loaded (N-11): through a handle
        // the file has not imported, the qualifier is every segment before
        // the item.
        let handle = bound_path.is_none() && member.is_some_and(|m| m.handles.contains_key(first));
        let k = match found {
            Some(k) => k,
            None if handle && longest >= 2 => longest,
            None => return false,
        };
        let Some(&(_, last_member)) = chain.get(k - 2) else {
            return false;
        };
        let span = Span::new(
            ast.token_span(root).start as usize,
            ast.token_span(last_member).end as usize,
        );
        let path = path_of(k);
        let item = chain.get(k - 1).map_or("", |&(_, m)| ast.text(m));
        let imported = import_of(k).and_then(|i| self.imports.list.get(i));
        let unbound_import = imported.is_some_and(|imp| !imp.binds);
        let binding = imported.filter(|imp| imp.binds).map(|imp| imp.name.clone());
        let d = match &binding {
            // A local named `q` would take the rewritten use (design 615).
            Some(q) if self.visible.get(q).is_some_and(|v| !v.is_empty()) => Diagnostic::error(
                "name-qualifier-invalid",
                span,
                format!(
                    "a qualifier is one name: `{path}` is imported as `{q}`, which the local \
                     `{q}` hides here: rename the local"
                ),
            ),
            Some(q) => Diagnostic::error(
                "name-qualifier-invalid",
                span,
                format!(
                    "a qualifier is one name: `{path}` is imported as `{q}`, so write \
                     `{q}.{item}`"
                ),
            )
            .with_fix(
                format!("write `{q}`"),
                Applicability::Safe,
                vec![Edit {
                    span,
                    replace: q.clone(),
                }],
            ),
            None => {
                let last = segs.get(k - 1).copied().unwrap_or_default();
                let advice = if unbound_import {
                    // Its own E0153 or E0160 says why it binds nothing.
                    let alias = segs
                        .get(k.saturating_sub(2)..k)
                        .unwrap_or_default()
                        .join("_");
                    format!(
                        "the import of `{path}` binds nothing; give it an alias, as `import \
                         {path} as {alias}`, and write `{alias}.{item}`"
                    )
                } else if found.is_none() {
                    // Through an unbound handle, `{last}` may be a module
                    // or an item of the root module: name both.
                    format!(
                        "import `{first}` and write `{first}.{}`, or import `{path}` and write \
                         `{last}.{item}`",
                        segs.get(1..k)
                            .unwrap_or_default()
                            .iter()
                            .chain([&item])
                            .copied()
                            .collect::<Vec<_>>()
                            .join(".")
                    )
                } else {
                    format!("import `{path}` and write `{last}.{item}`")
                };
                Diagnostic::error(
                    "name-qualifier-invalid",
                    span,
                    format!("a qualifier is one name: {advice}"),
                )
            }
        };
        // The import counts as used, so no E0162 joins this report; so does
        // a bound qualifier written at the base.
        if let Some(q) = &binding {
            self.imports.use_name(q);
        }
        if bound_path.is_some() {
            self.imports.use_name(first);
        }
        self.out.push(d);
        self.res.dotted.insert(base);
        for &(node, _) in chain.iter().take(k - 1) {
            self.res.dotted.insert(node);
        }
        true
    }

    /// A `FieldExpr`: a member of an imported module, or an associated
    /// function path, `T.f` or `m.T.f`, that may be deprecated.
    fn field_expr(&mut self, n: u32) {
        let ast = self.ast;
        let Some(base) = ast.nodes(n).next() else {
            return;
        };
        let Some(member) = ast.tokens(n).last() else {
            return;
        };
        let member_kind = ast.token(member).map(|t| t.kind);
        let span = ast.span(n);
        let name = ast.text(member).to_string();
        match ast.kind(base) {
            Some(SyntaxKind::NameExpr) => {
                if let Some(q) = ast.lower(base) {
                    let Some(target) = self.import_target(ast.text(q)) else {
                        return;
                    };
                    let want = match member_kind {
                        Some(TokenKind::Lower) => Want::Value,
                        Some(TokenKind::Upper) if self.is_field_base(n) => Want::TypeOrCtor,
                        Some(TokenKind::Upper) => Want::CtorOrType,
                        _ => return,
                    };
                    self.member(q, member, want);
                    if let Target::Std(sm) = target
                        && sm.name == "testing"
                        && sm.values.contains(&name.as_str())
                        && !self.in_test
                    {
                        self.out.push(Diagnostic::error(
                            "test-simulation-forbidden",
                            span,
                            format!(
                                "`{}.{name}` scripts the simulated `Io`, which exists only in test files: move this call into a `_test.agl` file",
                                ast.text(q)
                            ),
                        ));
                    }
                    if want == Want::CtorOrType
                        && let Some(what) = self.member_kind(target, &name)
                    {
                        let shown = format!("{}.{name}", ast.text(q));
                        self.type_as_value(n, shown, what);
                    }
                    if let (Target::Module(m), Want::Value) = (target, want) {
                        self.deprecated_use(&(m, None, name), n, span);
                    }
                } else if let Some(t) = ast.upper(base) {
                    let ty = ast.text(t);
                    let is_param = self
                        .tparams
                        .iter()
                        .any(|(_, ps)| ps.iter().any(|p| p == ty));
                    if member_kind == Some(TokenKind::Lower) && !is_param {
                        self.deprecated_use(&(self.module, Some(ty.to_string()), name), n, span);
                    }
                    // `Test.equal` outside a test file (E0800). Other
                    // test-file types are reported at the member (E0801).
                    if ty == crate::types::TEST && !is_param {
                        self.test_upper(t, ty, false);
                    }
                }
            }
            Some(SyntaxKind::FieldExpr) => {
                // `m.T.f`
                let (Some(inner), Some(ty)) = (ast.nodes(base).next(), ast.tokens(base).last())
                else {
                    return;
                };
                let Some(q) = ast.lower(inner) else { return };
                if ast.kind(inner) != Some(SyntaxKind::NameExpr)
                    || ast.token(ty).map(|t| t.kind) != Some(TokenKind::Upper)
                    || member_kind != Some(TokenKind::Lower)
                {
                    return;
                }
                if let Some(Target::Std(sm)) = self.import_target(ast.text(q))
                    && sm.name == "sql"
                    && ast.text(ty) == "Statement"
                {
                    self.statement_member(n, ast.text(q), &name);
                }
                if let Some(Target::Module(m)) = self.import_target(ast.text(q)) {
                    if name == "of" {
                        self.opaque_of(n, m, ast.text(q), ast.text(ty));
                    }
                    let key = (m, Some(ast.text(ty).to_string()), name);
                    self.deprecated_use(&key, n, span);
                }
            }
            _ => {}
        }
    }

    /// What the local or prelude type `name` is, for a use as a value.
    fn local_kind(&self, name: &str) -> AsValue {
        let param = self
            .tparams
            .iter()
            .any(|(_, ps)| ps.iter().any(|p| p == name));
        if param {
            return AsValue::Param;
        }
        if let Some(it) = self.table.types.get(name) {
            return self.table_kind(self.module, it, name, None);
        }
        prelude_kind(name)
    }

    /// What `q.name` is when it is a visible type with no constructor of
    /// its name; `None` otherwise, as for a member already reported.
    fn member_kind(&self, target: Target, name: &str) -> Option<AsValue> {
        match target {
            Target::Module(m) => {
                let table = self.tables.get(m)?;
                if table.ctors.contains_key(name) {
                    return None;
                }
                let it = table.types.get(name).filter(|it| it.public)?;
                Some(self.table_kind(m, it, name, Some(m)))
            }
            Target::Std(sm) => {
                if std_lib::STD_INTERFACES.contains(&(sm.name, name)) {
                    return Some(AsValue::Interface { package: false });
                }
                let opaque = sm.types.iter().find(|(n, _)| *n == name)?.1;
                let ctor = sm.ctors.iter().any(|(n, _)| *n == name);
                (!opaque && !ctor).then_some(AsValue::Other)
            }
            _ => None,
        }
    }

    fn module_path_of(&self, m: usize) -> String {
        self.pkg
            .modules
            .get(m)
            .map(|md| md.path.clone())
            .unwrap_or_default()
    }

    /// What type `it` of module `m`'s table is. `via` is set when the use
    /// reaches it through an import.
    fn table_kind(&self, m: usize, it: &Item, name: &str, via: Option<usize>) -> AsValue {
        let Some(table) = self.tables.get(m) else {
            return AsValue::Other;
        };
        match it.kind {
            ItemKind::Interface => AsValue::Interface { package: true },
            _ => match table.shapes.get(name) {
                Some(Shape::Refinement {
                    opaque,
                    int,
                    generic,
                }) => AsValue::Refinement {
                    int: *int,
                    generic: *generic,
                    hidden: (*opaque && via.is_some()).then(|| self.module_path_of(m)),
                },
                Some(Shape::Sum { first, fields }) => {
                    let hidden = via.is_some() && table.ctors.get(first).is_some_and(|c| !c.public);
                    let hidden = hidden.then(|| self.module_path_of(m));
                    AsValue::Sum {
                        first: first.clone(),
                        fields: *fields,
                        hidden,
                    }
                }
                None => AsValue::Other,
            },
        }
    }

    /// E0199: type `shown` used as a value at `node`, a `NameExpr` or the
    /// `FieldExpr` `m.T` (decision VA-1).
    fn type_as_value(&mut self, node: u32, shown: String, what: AsValue) {
        // Whether a package's interface makes a value depends on its
        // signatures, so the type pass judges it (decision IF-2).
        if matches!(what, AsValue::Interface { package: true }) {
            return;
        }
        if !self.unknown_reported.insert(format!("value:{shown}")) {
            return;
        }
        let span = self.ast.span(node);
        if matches!(what, AsValue::Interface { .. }) && self.is_callee(node) {
            let whose = if shown.contains('.') {
                "the standard library"
            } else {
                "the prelude"
            };
            self.out.push(Diagnostic::error(
                "type-interface-value-forbidden",
                span,
                crate::types::unusable(&shown, &crate::types::Unusable::Library(whose)),
            ));
            return;
        }
        let message = match &what {
            AsValue::Refinement {
                hidden: Some(path), ..
            } => format!(
                "`{shown}` is a refinement, not a constructor, and its checked constructor \
                 `{shown}.of` is private to module `{path}`"
            ),
            AsValue::Refinement { int, generic, .. } => {
                let result = if *generic {
                    "an `Option`".to_string()
                } else {
                    format!("`Option<{shown}>`")
                };
                let example = if *int {
                    format!(", as `let p: {shown} = 3`")
                } else {
                    String::new()
                };
                format!(
                    "`{shown}` is a refinement, not a constructor: `{shown}.of(x)` checks a value \
                     and returns {result}, and a literal of its base type takes the type from \
                     context{example}"
                )
            }
            AsValue::Sum {
                hidden: Some(path), ..
            } => format!(
                "`{shown}` is a sum type, not a value, and its variants are private to module \
                 `{path}`"
            ),
            AsValue::Sum { first, fields, .. } => {
                let prefix = shown.rsplit_once('.').map_or("", |(q, _)| q);
                let dot = if prefix.is_empty() { "" } else { "." };
                let args = if *fields { "(…)" } else { "" };
                format!(
                    "`{shown}` is a sum type, not a value: name a variant, as \
                     `{prefix}{dot}{first}{args}`"
                )
            }
            AsValue::Interface { .. } => format!(
                "`{shown}` is an interface, not a value: its methods are called on a value of a \
                 type that implements it"
            ),
            AsValue::Numeric => format!(
                "`{shown}` is a type, not a value: `{shown}(x)` converts a number that always \
                 fits, and every other conversion is named, as `x.to_int()` or `f.round()`"
            ),
            AsValue::Char => format!(
                "`{shown}` is a type, not a value: `{shown}.of(n)` gives the character with code \
                 point `n`, or None"
            ),
            AsValue::Param => format!("`{shown}` is a type parameter, not a value"),
            AsValue::Other => format!("`{shown}` is a type, not a value"),
        };
        let mut d = Diagnostic::error("name-type-value-forbidden", span, message);
        let call = self.parent().filter(|&p| {
            self.ast.kind(p) == Some(SyntaxKind::CallExpr) && self.ast.nodes(p).next() == Some(node)
        });
        let call = call.filter(|&c| self.one_positional(c));
        // A prelude refinement's `.of` is not modelled (STD-1), so the
        // checker cannot vouch for the rename.
        let modelled = !std_lib::PRELUDE_REFINEMENTS.contains(&shown.as_str());
        if let (AsValue::Refinement { hidden: None, .. }, Some(c), true) = (&what, call, modelled) {
            let end = self.ast.span(node).end as usize;
            d = d.with_fix(
                format!("check the value with `{shown}.of`, which returns an `Option`"),
                Applicability::Review,
                vec![insert(end, ".of")],
            );
            self.res.of_fixes.push((self.out.len(), c));
        }
        self.out.push(d);
    }

    /// E0197 for `q.R.of` from another module when `R` is a `pub opaque`
    /// refinement: `.of` is its checked constructor (decision VA-8).
    fn opaque_of(&mut self, n: u32, m: usize, q: &str, ty: &str) {
        let Some(table) = self.tables.get(m) else {
            return;
        };
        let hidden = m != self.module
            && table.types.get(ty).is_some_and(|it| it.public)
            && matches!(
                table.shapes.get(ty),
                Some(Shape::Refinement { opaque: true, .. })
            );
        if !hidden || !self.unknown_reported.insert(format!("{q}.{ty}.of")) {
            return;
        }
        let path = self
            .pkg
            .modules
            .get(m)
            .map(|md| md.path.as_str())
            .unwrap_or_default();
        self.out.push(Diagnostic::error(
            "name-constructor-private",
            self.ast.span(n),
            format!(
                "`{q}.{ty}.of` is the checked constructor of a `pub opaque` refinement, which \
                 module `{path}` does not export"
            ),
        ));
    }

    /// E0199 for `q.Statement.f`: a SQL statement is made only from a
    /// plain literal, so the type has no members (T-17, decision SQ-8).
    fn statement_member(&mut self, n: u32, q: &str, name: &str) {
        if !self
            .unknown_reported
            .insert(format!("{q}.Statement.{name}"))
        {
            return;
        }
        self.out.push(Diagnostic::error(
            "name-member-unknown",
            self.ast.span(n),
            format!(
                "`{q}.Statement` has no member `{name}`: a SQL statement is made only from a \
                 plain literal where one is expected, with no conversion"
            ),
        ));
    }

    /// Whether call `c` has exactly one argument, with no label.
    fn one_positional(&self, c: u32) -> bool {
        let Some(list) = self
            .ast
            .nodes(c)
            .find(|&k| self.ast.kind(k) == Some(SyntaxKind::ArgList))
        else {
            return false;
        };
        let mut args = self.ast.nodes(list).filter(|&a| {
            matches!(
                self.ast.kind(a),
                Some(SyntaxKind::Arg | SyntaxKind::ArgRest)
            )
        });
        match (args.next(), args.next()) {
            (Some(a), None) => self.ast.lower(a).is_none(),
            _ => false,
        }
    }

    /// Whether `n` is the base of the `FieldExpr` that holds it, as
    /// `m.Money` is in `m.Money.usd`.
    fn is_field_base(&self, n: u32) -> bool {
        self.parent().is_some_and(|p| {
            self.ast.kind(p) == Some(SyntaxKind::FieldExpr) && self.ast.nodes(p).next() == Some(n)
        })
    }

    /// Checks that member `t` of the import `q` exists and is visible: E0199
    /// or E0197, once per member per file.
    fn member(&mut self, q: u32, t: u32, want: Want) {
        let (qn, name) = (self.ast.text(q), self.ast.text(t));
        let Some((target, at)) = self
            .imports
            .by_name
            .get(qn)
            .and_then(|&i| self.imports.list.get(i).map(|imp| (imp.target, i)))
        else {
            return;
        };
        // An import of a module of test files only binds with no target
        // (E0801 at the import), but a function it names is still used:
        // that report is the one root cause, so no E0803 joins it.
        if matches!(target, Target::Unknown)
            && want == Want::Value
            && let Some(it) = self
                .imports
                .list
                .get(at)
                .and_then(|imp| self.pkg.resolve(self.pkg.package_of(self.unit), &imp.path))
                .and_then(|m| self.tables.get(m))
                .and_then(|table| table.lower.get(name))
        {
            let it = *it;
            self.fn_use(&it, self.ast.token_span(t), true, false);
        }
        let what = match want {
            Want::Value => "function or constant",
            Want::Type => "type",
            Want::Ctor => "constructor",
            Want::CtorOrType | Want::TypeOrCtor => "constructor or type",
        };
        let problem = match target {
            Target::Module(m) => {
                let (Some(table), Some(module)) = (self.tables.get(m), self.pkg.modules.get(m))
                else {
                    return;
                };
                let found: Option<&Item> = match want {
                    Want::Value => table.lower.get(name),
                    Want::Type => table.types.get(name),
                    Want::Ctor => table.ctors.get(name),
                    Want::CtorOrType => table.ctors.get(name).or_else(|| table.types.get(name)),
                    Want::TypeOrCtor => table.types.get(name).or_else(|| table.ctors.get(name)),
                };
                // A use of another module's function. `reported` matters
                // only for a test, which is private there, so E0197 or
                // E0801 already reports it.
                if let Some(it) = found {
                    self.fn_use(it, self.ast.token_span(t), true, false);
                    if want != Want::Value {
                        let span = Span::new(
                            self.ast.token_span(q).start as usize,
                            self.ast.token_span(t).end as usize,
                        );
                        self.deprecated_type(m, name, span);
                    }
                }
                match found {
                    None => Some((
                        "name-member-unknown",
                        format!("module `{}` has no {what} `{name}`", module.path),
                    )),
                    Some(it) if !it.public && it.kind == ItemKind::Ctor => Some((
                        "name-constructor-private",
                        format!(
                            "`{qn}.{name}` cannot be used here: module `{}` does not export the \
                             constructor, because its type is private or `pub opaque`",
                            module.path
                        ),
                    )),
                    // A test is private, and making it `pub` is E0802.
                    Some(it)
                        if !it.public
                            && it.kind == ItemKind::Fn
                            && name.starts_with(crate::test_fns::PREFIX)
                            && self.pkg.is_test(it.unit) =>
                    {
                        Some((
                            "test-call-forbidden",
                            format!(
                                "`{qn}.{name}` is a test of module `{}`, and only the test \
                                 runner calls a test",
                                module.path
                            ),
                        ))
                    }
                    Some(it) if !it.public => Some((
                        "name-member-private",
                        format!(
                            "`{qn}.{name}` is private to module `{}`; mark the {} `pub` there to \
                             use it here",
                            module.path,
                            it.kind.noun()
                        ),
                    )),
                    Some(it) if !self.pkg.may_use(self.unit, it.unit) => Some((
                        "test-item-use-forbidden",
                        test_item_message(&format!("{qn}.{name}")),
                    )),
                    Some(_) => None,
                }
            }
            // An open module's listed types are checked too, so an
            // opaque one is not built (decision SQ-7).
            Target::Std(sm) => {
                let value = sm.values.contains(&name);
                let ty = sm.types.iter().find(|(n, _)| *n == name);
                let ctor = sm.ctors.iter().any(|(n, _)| *n == name);
                let opaque = ty.is_some_and(|&(_, o)| o);
                let found = match want {
                    Want::Value => value,
                    Want::Type => ty.is_some(),
                    Want::Ctor => ctor,
                    Want::CtorOrType | Want::TypeOrCtor => ctor || ty.is_some(),
                };
                // Built as a value, an opaque type's name is its hidden
                // constructor (decision N-22).
                let hidden = !ctor && opaque && matches!(want, Want::Ctor | Want::CtorOrType);
                if hidden {
                    Some((
                        "name-constructor-private",
                        format!(
                            "`{qn}.{name}` cannot be built here: module `std.{}` exports the type \
                             `{name}` but no constructor for it",
                            sm.name
                        ),
                    ))
                } else if !found && sm.closed {
                    Some((
                        "name-member-unknown",
                        format!("module `std.{}` has no {what} `{name}`", sm.name),
                    ))
                } else {
                    None
                }
            }
            _ => None,
        };
        let Some((code, message)) = problem else {
            return;
        };
        if !self.unknown_reported.insert(format!("{qn}.{name}")) {
            return;
        }
        let span = Span::new(
            self.ast.token_span(q).start as usize,
            self.ast.token_span(t).end as usize,
        );
        self.out.push(Diagnostic::error(code, span, message));
    }

    /// Records an unresolved upper-case name; reported after the walk.
    fn unknown_upper(&mut self, t: u32, want: Want) {
        let name = self.ast.text(t);
        let at = (self.ast.token_span(t), want);
        if want == Want::CtorOrType {
            // The open scopes hold exactly the visible bindings.
            let hidden: Vec<String> = self
                .scopes
                .iter()
                .flatten()
                .filter_map(|&id| self.bindings.get(id))
                .filter(|b| self.imports.by_name.contains_key(&b.name))
                .map(|b| b.name.clone())
                .collect();
            if !hidden.is_empty() {
                self.upper_hidden
                    .entry(name.to_string())
                    .or_default()
                    .extend(hidden);
            }
        }
        match self
            .unknown_upper_at
            .get(name)
            .and_then(|&i| self.unknown_upper.get_mut(i))
        {
            Some((_, uses)) => uses.push(at),
            None => {
                self.unknown_upper_at
                    .insert(name.to_string(), self.unknown_upper.len());
                self.unknown_upper.push((name.to_string(), vec![at]));
            }
        }
    }

    /// E0199 once per unresolved upper-case name. When exactly one import
    /// of the file exports the name in the namespace of every use, one safe
    /// fix qualifies every use (decision N-25).
    fn report_unknown_upper(&mut self) {
        for (name, uses) in std::mem::take(&mut self.unknown_upper) {
            let Some(&(first, _)) = uses.first() else {
                continue;
            };
            // Only a pattern cannot name an interface of this file.
            if let AsValue::Interface { .. } = self.local_kind(&name) {
                let message = format!(
                    "`{name}` is an interface, and a value of it has no pattern: what it was made \
                     from is not known, so call its methods, or bind it to a name"
                );
                self.out
                    .push(Diagnostic::error("name-type-unknown", first, message));
                continue;
            }
            let mut via: Vec<&str> = Vec::new();
            for (seg, &i) in &self.imports.by_name {
                let Some(imp) = self.imports.list.get(i) else {
                    continue;
                };
                let (ctor, ty) = match imp.target {
                    Target::Module(m) => self.tables.get(m).map_or((false, false), |t| {
                        (
                            t.ctors.get(&name).is_some_and(|c| c.public),
                            t.types.get(&name).is_some_and(|c| c.public),
                        )
                    }),
                    Target::Std(sm) => (
                        sm.ctors.iter().any(|(n, _)| *n == name),
                        sm.types.iter().any(|(n, _)| *n == name),
                    ),
                    _ => (false, false),
                };
                let exports = uses.iter().all(|&(_, want)| match want {
                    Want::Type => ty,
                    Want::Ctor => ctor,
                    _ => ctor || ty,
                });
                if exports {
                    via.push(seg);
                }
            }
            via.sort_unstable();
            if let [seg] = via.as_slice() {
                // A local named `seg` at a value use would take the
                // qualified name there: no fix (design 615).
                // The import stays unused then.
                let hidden = self
                    .upper_hidden
                    .get(&name)
                    .is_some_and(|h| h.contains(*seg));
                let seg = seg.to_string();
                if hidden {
                    let path = self
                        .imports
                        .by_name
                        .get(&seg)
                        .and_then(|&i| self.imports.list.get(i))
                        .map_or(seg.as_str(), |imp| imp.path.as_str());
                    let at = if uses.len() == 1 {
                        "here"
                    } else {
                        "at one of its uses"
                    };
                    let message = format!(
                        "unknown name `{name}`: module `{path}` exports it, imported as `{seg}`, \
                         which a local `{seg}` hides {at}: rename the local"
                    );
                    self.out
                        .push(Diagnostic::error("name-type-unknown", first, message));
                    continue;
                }
                self.imports.use_name(&seg);
                // Qualified, the owner would still be another module's type.
                if self.unknown_owners.contains(&name) {
                    let message = format!(
                        "unknown name `{name}`: `{seg}.{name}` is a type of another module, and \
                         only the module that defines a type gives it a method"
                    );
                    self.out
                        .push(Diagnostic::error("name-type-unknown", first, message));
                    continue;
                }
                let edits = uses
                    .iter()
                    .map(|(s, _)| insert(s.start as usize, &format!("{seg}.")))
                    .collect();
                self.out.push(
                    Diagnostic::error(
                        "name-type-unknown",
                        first,
                        format!(
                            "unknown name `{name}`: a name from another module is written \
                             through it, as `{seg}.{name}`"
                        ),
                    )
                    .with_fix(
                        format!("write `{seg}.{name}`"),
                        Applicability::Safe,
                        edits,
                    ),
                );
                continue;
            }
            let imported_other: Option<&str> = self.imports.list.iter().find_map(|imp| {
                let Target::Module(m) = imp.target else {
                    return None;
                };
                let t = self.tables.get(m)?;
                let has = t.ctors.get(&name).is_some_and(|c| c.public)
                    || t.types.get(&name).is_some_and(|c| c.public);
                has.then(|| self.pkg.modules.get(m).map(|md| md.path.as_str()))?
            });
            if let Some(path) = imported_other {
                let wants_type = uses.iter().any(|&(_, w)| w == Want::Type);
                let (has, needs) = if wants_type {
                    ("a constructor", "a type")
                } else {
                    ("a type", "a constructor")
                };
                let message = format!(
                    "unknown name `{name}`: module `{path}` exports `{name}` as {has}, but \
                     {needs} is needed here"
                );
                self.out
                    .push(Diagnostic::error("name-type-unknown", first, message));
                continue;
            }
            let elsewhere = self.pkg.modules.iter().enumerate().find(|&(m, _)| {
                m != self.module
                    && self.tables.get(m).is_some_and(|t| {
                        t.ctors.get(&name).is_some_and(|c| c.public)
                            || t.types.get(&name).is_some_and(|c| c.public)
                    })
            });
            // A primitive is a prelude type with no constructor: a pattern
            // cannot name it (#233).
            let primitive = crate::types::Prim::from_name(&name).is_some();
            let message = match elsewhere {
                None if primitive => format!(
                    "`{name}` is a prelude type with no constructor, so it is not a pattern: bind \
                     the value to a name, or match a literal or a range"
                ),
                Some((_, module)) => {
                    let last = module.path.rsplit('.').next().unwrap_or_default();
                    format!(
                        "unknown name `{name}`: it is declared in module `{}`; import that \
                         module and write `{last}.{name}`",
                        module.path
                    )
                }
                None => format!(
                    "unknown name `{name}`: not a type, variant or interface of this module, a \
                     type parameter, or a prelude name"
                ),
            };
            self.out
                .push(Diagnostic::error("name-type-unknown", first, message));
        }
    }

    /// E0170 when `key` is a deprecated function. `node` is the use: a
    /// `NameExpr` or a `FieldExpr` path. Its inline fix gets its import
    /// edits after the walk, in `settle_renames`.
    fn deprecated_use(&mut self, key: &FnKey, node: u32, span: Span) {
        let Some(repl) = self.deps.map.get(key) else {
            return;
        };
        // `T.m` on a method that takes `self` is the type pass's E0199
        // (MB-8), whose fix comes first (decision MD-4).
        if self.deps.methods.contains(key) {
            return;
        }
        // Test files are exempt, so a deprecated function stays tested
        // until it is removed (DOC-SPEC 5).
        if self.in_test {
            return;
        }
        // A deprecated function's call to itself is not a use (AT-19).
        if self.module == key.0
            && let Some(&f) = self
                .open
                .iter()
                .rev()
                .find(|&&o| self.ast.kind(o) == Some(SyntaxKind::FnDecl))
            && self.deps.by_decl.contains_key(&(self.unit, f))
            && self.ast.lower(f).is_some_and(|t| self.ast.text(t) == key.2)
        {
            return;
        }
        let written = self.ast.src.get(span.range()).unwrap_or_default();
        let at = self.out.len();
        self.out.push(Diagnostic::error(
            "name-function-deprecated",
            span,
            deprecated_message(written, repl.message.as_deref()),
        ));
        let Some(mig) = repl.migration.as_deref() else {
            return;
        };
        // Only a call has a fix (decision AT-7).
        let Some(call) = self.parent().filter(|&p| {
            self.ast.kind(p) == Some(SyntaxKind::CallExpr) && self.ast.nodes(p).next() == Some(node)
        }) else {
            return;
        };
        let caller = inline::Caller {
            pkg: self.pkg,
            unit: self.unit,
            module: self.module,
            table: self.table,
            imports: self.imports,
        };
        // A local of the name would take the inlined use (AT-9).
        let Some(inline::Texts {
            texts,
            adds,
            through,
        }) = inline::texts(&caller, mig, |h| {
            self.visible.get(h).is_some_and(|v| !v.is_empty())
        })
        else {
            return;
        };
        let site = inline::Site {
            ast: self.ast,
            unit: self.unit,
            module: self.module,
            call,
            receiver: None,
            names: &self.deps.names,
            imports: self.imports,
            generic: &self.deps.generic,
        };
        let Some(planned) = inline::plan(&site, mig, &texts) else {
            return;
        };
        // The fix makes these imports used.
        for seg in &through {
            self.imports.use_name(seg);
        }
        self.renamed.push(Inline {
            at,
            planned,
            title: format!("replace the call with the body of `{written}`"),
            adds,
            qualifier: self.qualifier_of(node),
            through,
        });
    }

    /// `name-type-deprecated` for a use of type `name` of module `m` when it
    /// is deprecated, outside its own declaration and `impl` blocks and
    /// outside test files (decision AT-1b). There is no fix.
    fn deprecated_type(&mut self, m: usize, name: &str, span: Span) {
        let Some(dep) = self.deps.types.get(&(m, name.to_string())) else {
            return;
        };
        if self.in_test {
            return;
        }
        let own = m == self.module
            && self.open.iter().any(|&o| match self.ast.kind(o) {
                Some(SyntaxKind::TypeDecl) => {
                    self.ast.upper(o).is_some_and(|t| self.ast.text(t) == name)
                }
                Some(SyntaxKind::FnDecl | SyntaxKind::ConstDecl) => {
                    self.ast.owner_name(o) == Some(name)
                }
                Some(SyntaxKind::ImplDecl) => self
                    .ast
                    .impl_target(o)
                    .filter(|&p| self.ast.qualifier(p).is_none())
                    .and_then(|p| self.ast.upper(p))
                    .is_some_and(|t| self.ast.text(t) == name),
                _ => false,
            });
        if own {
            return;
        }
        let written = self.ast.src.get(span.range()).unwrap_or_default();
        let message = deprecated_message(written, dep.message.as_deref());
        self.out
            .push(Diagnostic::error("name-type-deprecated", span, message));
    }

    /// The import named by the first segment of a `FieldExpr` path.
    fn qualifier_of(&self, node: u32) -> Option<String> {
        let mut n = node;
        while self.ast.kind(n) == Some(SyntaxKind::FieldExpr) {
            n = self.ast.nodes(n).next()?;
        }
        if n == node {
            return None;
        }
        let q = self.ast.text(self.ast.lower(n)?);
        self.imports.by_name.contains_key(q).then(|| q.to_string())
    }

    /// After the walk, gives each E0170 its inline fix: the body in place of
    /// the call; an import of each module the body names that the file
    /// lacks (none when its name is taken, decision N-29); and the removal
    /// of the path's own import when the call was its only use.
    fn settle_renames(&mut self) {
        'fixes: for r in std::mem::take(&mut self.renamed) {
            let mut edits = r.planned.edits;
            let drop_import = r.qualifier.as_ref().and_then(|q| {
                let imp = self
                    .imports
                    .by_name
                    .get(q)
                    .and_then(|&i| self.imports.list.get(i))?;
                // The import stays when the inlined text goes through it.
                let stays = r.through.contains(q) || r.adds.iter().any(|(_, s)| s == q);
                (imp.uses == 1 && !stays).then_some(imp.span)
            });
            let freed = r.qualifier.as_deref().filter(|_| drop_import.is_some());
            let mut title = r.title;
            let mut dropping = drop_import;
            for (path, seg) in &r.adds {
                // A name the import would bind is taken: no fix (N-29).
                if self.cannot_import(path, seg, freed).is_some() {
                    continue 'fixes;
                }
                edits.extend(self.add_import(path, dropping.take()));
                title = format!("{title} and import `{path}`");
            }
            if let Some(span) = dropping {
                edits.push(delete_line(self.ast.src, span));
            }
            if let Some(d) = self.out.get_mut(r.at) {
                d.fixes.push(diag::Fix {
                    title,
                    applicability: r.planned.applicability,
                    edits,
                });
            }
        }
    }

    /// Why this file cannot import `path` as `seg`, if it cannot: an
    /// import, an item or an unresolved name of the file takes it. A new import
    /// cannot close a cycle: the deprecated function's module already
    /// imports the body's, and the use site reaches that module.
    /// A local of the name elsewhere hides the import where it is visible,
    /// so only the one at the use counts, and `deprecated_use` checks it.
    /// `freed` is the import this fix removes: its name becomes free.
    fn cannot_import(&self, path: &str, seg: &str, freed: Option<&str>) -> Option<String> {
        let taken = (self.imports.by_name.contains_key(seg) && freed != Some(seg))
            || self.table.lower.contains_key(seg)
            || self.unknown_reported.contains(seg);
        taken.then(|| {
            format!("importing `{path}` here would bind `{seg}`, a name this file already uses")
        })
    }

    /// The edit that adds `import <path>` where `agl fmt` would put it, or
    /// replaces the line of the import `dropping` removes when it holds
    /// that place, so the edits never overlap. An insert goes at a line's
    /// end, after any trailing comment, or at a line's start.
    fn add_import(&self, path: &str, dropping: Option<Span>) -> Vec<Edit> {
        import_edits(self.ast, self.imports, path, dropping)
    }
}

/// The edit that adds `import <path>` to the file of `ast` where `agl fmt`
/// would put it, or replaces the line of the import `dropping` removes when
/// it holds that place, so the edits never overlap. An insert goes at a
/// line's end, after any trailing comment, or at a line's start. Both
/// inline fixes, of a function and of a method call, use it.
pub(crate) fn import_edits(
    ast: &Ast<'_>,
    imports: &FileImports,
    path: &str,
    dropping: Option<Span>,
) -> Vec<Edit> {
    let src = ast.src;
    let new_key = import_key(path);
    let line = format!("import {path}");
    let imports: Vec<&crate::imports::Import> = imports.list.iter().collect();
    let after = imports.iter().find(|imp| import_key(&imp.path) > new_key);
    let anchor = after.or(imports.last()).map(|imp| imp.span);
    if let (Some(a), Some(d)) = (anchor, dropping)
        && a == d
    {
        // The dropped import sits exactly where the new one goes: its
        // whole line, comment included, becomes the new import.
        let start = line_start(src, d.start as usize);
        return vec![Edit {
            span: Span::new(start, line_end(src, d.end as usize)),
            replace: line,
        }];
    }
    let mut edits = Vec::new();
    if let Some(d) = dropping {
        edits.push(delete_line(src, d));
    }
    let (at, replace) = match (after, imports.last()) {
        (Some(imp), _) => (
            line_start(src, imp.span.start as usize),
            format!("{line}\n"),
        ),
        (None, Some(last)) => (line_end(src, last.span.end as usize), format!("\n{line}")),
        (None, None) => (line_end(src, module_end(ast)), format!("\n\n{line}")),
    };
    edits.push(Edit {
        span: Span::new(at, at),
        replace,
    });
    edits
}

/// The end of the file's `module` declaration.
fn module_end(ast: &Ast<'_>) -> usize {
    ast.tree()
        .root()
        .and_then(|r| ast.node_of(r, SyntaxKind::ModuleDecl))
        .map_or(0, |m| ast.span(m).end as usize)
}

impl Walk<'_, '_> {
    /// E0199, or the idiom's code, once per name per file (decision N-17).
    fn unknown(&mut self, t: u32) {
        let name = self.ast.text(t);
        if !self.unknown_reported.insert(name.to_string()) {
            return;
        }
        let span = self.ast.token_span(t);
        let d = match IDIOMS.iter().find(|(w, _, _)| *w == name) {
            Some(&(_, code, message)) => Diagnostic::error(code, span, message),
            None => Diagnostic::error(
                "name-value-unknown",
                span,
                format!(
                    "unknown name `{name}`: not a local, a parameter, an item of this module, \
                     or a module imported in this file"
                ),
            ),
        };
        self.out.push(d);
    }

    /// E0163 for a plain literal in an expression.
    fn plain_literal(&mut self, n: u32) {
        let excluded = self
            .parent()
            .and_then(|p| self.ast.kind(p))
            .is_some_and(|k| {
                matches!(
                    k,
                    SyntaxKind::BenchDecl
                        | SyntaxKind::ForeignDecl
                        | SyntaxKind::RefineDef
                        | SyntaxKind::LiteralPat
                )
            });
        if excluded {
            return;
        }
        let toks: Vec<u32> = self.ast.tokens(n).collect();
        let Some(&start) = toks.first() else { return };
        let plain = matches!(self.ast.str_form(n), Some(StrForm::Plain | StrForm::Block));
        if !plain {
            return;
        }
        let mut braces = Vec::new();
        for &t in &toks {
            if self
                .ast
                .token(t)
                .is_some_and(|tok| tok.kind == TokenKind::StrPart)
            {
                scan_braces(self.ast.src, self.ast.token_span(t), &mut braces);
            }
        }
        let mut first = None;
        let mut matched = HashSet::new();
        for (i, b) in braces.iter().enumerate() {
            let Some(name) = &b.name else { continue };
            if self.names_binding(n, name) {
                first.get_or_insert(i);
                matched.insert(i);
            }
        }
        let Some(first) = first.and_then(|i| braces.get(i)) else {
            return;
        };
        let start_at = self.ast.token_span(start).start as usize;
        let mut embed = vec![insert(start_at, "f")];
        let mut keep = Vec::new();
        for (i, b) in braces.iter().enumerate() {
            if matched.contains(&i) {
                if let Some(dollar) = b.dollar {
                    embed.push(Edit {
                        span: Span::new(dollar, dollar + 1),
                        replace: String::new(),
                    });
                }
                keep.push(insert(b.open, "\\"));
            } else {
                embed.push(insert(b.open, "\\"));
                if let Some(close) = b.close {
                    embed.push(insert(close, "\\"));
                }
            }
        }
        let name = first.name.clone().unwrap_or_default();
        let d = Diagnostic::error(
            "name-plain-placeholder-forbidden",
            Span::new(first.dollar.unwrap_or(first.open), first.end),
            format!(
                "`{{{name}}}` in a plain literal is two braces and a word, not the value of \
                 `{name}`; a plain literal is a constant"
            ),
        )
        .with_fix(EMBED_FIX, Applicability::Review, embed)
        .with_fix("keep the braces as text", Applicability::Review, keep);
        self.res.plain_fixes.push((self.out.len(), n));
        self.out.push(d);
    }

    /// E0400: a place that does not start at a `var`, a `mut` parameter or
    /// `mut self`. An unresolved root, or a `var` captured by a closure
    /// (E0420, flow checks), is not reported here.
    fn check_place(&mut self, place: u32, assign: bool) {
        let Some(root) = self.place_root(place) else {
            return;
        };
        let verb = if assign {
            "assigned"
        } else {
            "passed as `mut`"
        };
        let span = self.ast.span(root);
        match self.ast.kind(root) {
            Some(SyntaxKind::NameExpr) => {}
            Some(SyntaxKind::ErrorExpr) | None => return,
            // A call's result, a literal, a constructor: a temporary
            // (decision MC-1).
            Some(_) => {
                self.out.push(Diagnostic::error(
                    "name-temporary-immutable",
                    span,
                    format!(
                        "this is a temporary value, so it cannot be {verb}: only a `var`, a `mut` parameter or a field path of one can"
                    ),
                ));
                return;
            }
        }
        if let Some((name, related)) = self.captured_mutable(root) {
            let mut d = Diagnostic::error(
                "closure-capture-immutable",
                span,
                format!(
                    "`{name}` is captured by this closure, which works on its own copy, so it cannot be {verb}: return the new value from the closure instead"
                ),
            );
            if let Some(r) = related {
                d.related.push(Related {
                    span: r,
                    message: format!("`{name}` is bound here"),
                });
            }
            self.out.push(d);
            return;
        }
        let Some(f) = self.frozen(root) else {
            return;
        };
        let mut d = Diagnostic::error(
            "name-binding-immutable",
            span,
            format!("`{}` cannot be {verb}: {}", f.name, f.reason()),
        );
        if let Some(r) = f.related {
            if let Some(stmt) = f.copied {
                self.res.copied.push((self.out.len(), stmt, r));
            }
            d.related.push(Related {
                span: r,
                message: format!("`{}` is bound here", f.name),
            });
        }
        self.out.push(d);
    }

    /// The expression a place starts at, through its fields and
    /// parentheses, which are transparent (decision MC-4).
    fn place_root(&self, place: u32) -> Option<u32> {
        let mut root = place;
        while matches!(
            self.ast.kind(root),
            Some(SyntaxKind::FieldExpr | SyntaxKind::ParenExpr)
        ) {
            root = self.ast.nodes(root).next()?;
        }
        Some(root)
    }

    /// The name and binding span of `root` when it is a `var`, a `mut`
    /// parameter or `mut self` that an enclosing closure captures (E0420,
    /// DOC-SPEC 5): a closure works on its own copy.
    fn captured_mutable(&self, root: u32) -> Option<(String, Option<Span>)> {
        if self.ast.kind(root) != Some(SyntaxKind::NameExpr) {
            return None;
        }
        if self.ast.has_keyword(root, Keyword::SelfValue) {
            return (!self.lambda_nodes.is_empty() && self.receiver_is_mut() == Some(true))
                .then(|| ("self".to_string(), None));
        }
        let (id, _) = self.res.captures.get(&root)?;
        let b = self.bindings.get(*id)?;
        b.mutable.then(|| (b.name.clone(), Some(b.span)))
    }

    /// Why the name `root` cannot change, or `None` when it can (or when
    /// that is another rule's: a capture is E0420's).
    fn frozen(&self, root: u32) -> Option<Frozen> {
        let ast = self.ast;
        if ast.kind(root) != Some(SyntaxKind::NameExpr) {
            return None;
        }
        if ast.has_keyword(root, Keyword::SelfValue) {
            // `self` without `mut self` is frozen, captured or not (MC-5);
            // a captured `mut self` is E0420's.
            if self.receiver_is_mut() != Some(false) {
                return None;
            }
            let written = if self.receiver_is_take() {
                "take self"
            } else {
                "self"
            };
            return Some(Frozen {
                name: "self".to_string(),
                why: format!("the method takes `{written}`, not `mut self`"),
                copied: None,
                related: None,
            });
        }
        if let Some(t) = ast.upper(root) {
            let name = ast.text(t).to_string();
            if self.table.ctors.contains_key(&name) || std_lib::prelude_ctor(&name).is_some() {
                return Some(Frozen {
                    why: format!(
                        "`{name}` builds a new value, a temporary whose change would be lost"
                    ),
                    name,
                    copied: None,
                    related: None,
                });
            }
            return Some(Frozen {
                why: format!("`{name}` is a type, and a path through it names a constant"),
                name,
                copied: None,
                related: None,
            });
        }
        let name = ast.text(ast.lower(root)?).to_string();
        if let Some(&id) = self.res.locals.get(&root) {
            let b = self.bindings.get(id)?;
            // A captured `var` or `mut` parameter is E0420's (flow
            // checks); a captured `let` is as frozen as an uncaptured one
            // (decision MC-5).
            if b.mutable {
                return None;
            }
            // A range has no elements: its name is a number the loop counts.
            let copied = (ast.kind(b.form) == Some(SyntaxKind::ForStmt)
                && !ast.loops_over_range(b.form))
            .then_some(b.form);
            let why = if b.param {
                format!("`{name}` is a parameter without `mut`")
            } else if copied.is_some() {
                format!(
                    "`{name}` is a copy taken from the `for` loop's element, so a change to it would be lost"
                )
            } else {
                format!("`{name}` is bound with `let` or by a pattern, not `var`")
            };
            return Some(Frozen {
                name,
                why,
                copied,
                related: Some(b.span),
            });
        }
        if self.imports.by_name.contains_key(&name) && !self.table.lower.contains_key(&name) {
            return Some(Frozen {
                why: format!("`{name}` is a module, and a path through it names its items"),
                name,
                copied: None,
                related: None,
            });
        }
        let item = self.table.lower.get(&name)?;
        let what = item.kind.noun();
        Some(Frozen {
            why: format!("`{name}` is a {what} of this module"),
            copied: None,
            related: (item.unit == self.unit).then_some(item.span),
            name,
        })
    }

    /// The entry of [`Resolved::loop_roots`] for `ForStmt` `stmt`. A closure
    /// changes only its own copy of a name it captures, and a name bound to
    /// a part of another value would only change that copy, so neither has
    /// one.
    fn loop_root(&self, stmt: u32) -> Option<String> {
        let ast = self.ast;
        let iter = ast.nodes(stmt).nth(1)?;
        let root = match ast.kind(iter) {
            Some(SyntaxKind::CallExpr) => self.place_root(ast.nodes(iter).next()?)?,
            _ => self.place_root(iter)?,
        };
        if ast.has_keyword(root, Keyword::SelfValue) {
            return match self.receiver_is_mut() {
                _ if !self.lambda_nodes.is_empty() => None,
                Some(true) => Some(String::new()),
                _ => Some("; the method must take `mut self`".into()),
            };
        }
        let b = self.bindings.get(*self.res.locals.get(&root)?)?;
        if self.res.captures.contains_key(&root) {
            None
        } else if b.mutable {
            Some(String::new())
        } else {
            matches!(
                ast.kind(b.form),
                Some(SyntaxKind::FnDecl | SyntaxKind::LetStmt)
            )
            .then(|| format!("; `{}` must be a `var` or a `mut` parameter", b.name))
        }
    }

    /// For a method call `r.m(…)`, records why `r`'s root cannot change.
    fn method_receiver(&mut self, call: u32) {
        let Some(callee) = self.ast.nodes(call).next() else {
            return;
        };
        if self.ast.kind(callee) != Some(SyntaxKind::FieldExpr) {
            return;
        }
        let Some(base) = self.ast.nodes(callee).next() else {
            return;
        };
        // Through a path, `I.m(r, …)`, the receiver is argument 0 (design
        // 015). The type pass decides whether the base is a path, and asks
        // only about the receiver it settles on.
        let path = self
            .ast
            .tokens(base)
            .last()
            .is_some_and(|t| self.ast.token(t).map(|k| k.kind) == Some(TokenKind::Upper));
        let first = self
            .ast
            .node_of(call, SyntaxKind::ArgList)
            .and_then(|l| self.ast.nodes(l).next())
            .and_then(|a| self.ast.nodes(a).next())
            .filter(|_| path);
        for r in std::iter::once(base).chain(first) {
            let Some(root) = self.place_root(r) else {
                continue;
            };
            if let Some((name, _)) = self.captured_mutable(root) {
                self.res.captured_mut.insert(root, name);
            } else if let Some(f) = self.frozen(root) {
                self.res.frozen.insert(root, f);
            }
        }
    }

    /// Whether `n` is a stale `deprecated use` clause of a function that an
    /// `impl` line relies on, whose path is left unresolved (decision MD-1).
    fn rejected_clause(&self, n: u32) -> bool {
        self.ast.kind(n) == Some(SyntaxKind::Clause)
            && self
                .ast
                .tokens(n)
                .next()
                .is_some_and(|t| self.ast.text(t) == "deprecated")
            && self
                .open
                .iter()
                .rev()
                .any(|&o| matches!(self.deps.by_decl.get(&(self.unit, o)), Some(None)))
    }

    /// Whether the innermost open function's receiver is `take self`.
    fn receiver_is_take(&self) -> bool {
        let Some(f) = self
            .open
            .iter()
            .rev()
            .find(|&&n| self.ast.kind(n) == Some(SyntaxKind::FnDecl))
        else {
            return false;
        };
        self.ast
            .node_of(*f, SyntaxKind::ParamList)
            .and_then(|ps| {
                self.ast
                    .nodes(ps)
                    .find(|&p| self.ast.has_keyword(p, Keyword::SelfValue))
            })
            .is_some_and(|r| self.ast.has_keyword(r, Keyword::Take))
    }

    /// Whether the innermost open function's receiver is `mut self`;
    /// `None` when it has no receiver.
    fn receiver_is_mut(&self) -> Option<bool> {
        let f = self
            .open
            .iter()
            .rev()
            .find(|&&n| self.ast.kind(n) == Some(SyntaxKind::FnDecl))?;
        let params = self.ast.node_of(*f, SyntaxKind::ParamList)?;
        let recv = self
            .ast
            .nodes(params)
            .find(|&p| self.ast.has_keyword(p, Keyword::SelfValue))?;
        Some(self.ast.has_keyword(recv, Keyword::Mut))
    }

    /// Whether `name` is a binding in scope: a local, a parameter or a
    /// module constant (decision N-9). Marks a local used.
    fn names_binding(&mut self, n: u32, name: &str) -> bool {
        if let Some(&id) = self.visible.get(name).and_then(|v| v.last()) {
            if let Some(b) = self.bindings.get_mut(id) {
                b.used = true;
                let closure = self.lambda_nodes.get(b.depth).copied();
                self.res
                    .plain_names
                    .entry(n)
                    .or_default()
                    .push((id, closure));
            }
            return true;
        }
        self.table
            .lower
            .get(name)
            .is_some_and(|i| i.kind == ItemKind::Const)
    }
}

/// The start of the line that holds byte `at`.
fn line_start(src: &str, at: usize) -> usize {
    src.get(..at)
        .and_then(|s| s.rfind('\n'))
        .map_or(0, |i| i + 1)
}

/// The end of the line that holds byte `at`, before its newline.
fn line_end(src: &str, at: usize) -> usize {
    src.get(at..)
        .and_then(|s| s.find('\n'))
        .map_or(src.len(), |i| at + i)
}

/// The text of `name-function-deprecated` for a use written `written`.
pub(crate) fn deprecated_message(written: &str, message: Option<&str>) -> String {
    match message {
        Some(m) => format!("`{written}` is deprecated: {m}"),
        None => format!("`{written}` is deprecated"),
    }
}

fn insert(at: usize, text: &str) -> Edit {
    Edit {
        span: Span::new(at, at),
        replace: text.into(),
    }
}

/// An unescaped `{` in a plain literal: a placeholder-shaped `{ident}` (or
/// `${ident}`) when `name` is set, else a lone brace.
#[derive(Debug, PartialEq, Eq)]
struct Brace {
    open: usize,
    /// The unescaped `}` that closes a lone brace on the same part, if any.
    close: Option<usize>,
    /// The byte after the closing `}` of a placeholder shape.
    end: usize,
    name: Option<String>,
    dollar: Option<usize>,
}

/// Finds every unescaped brace in the raw text of one string part. A
/// lone `}` is recorded as a `Brace` with no name whose `open` is the `}`.
fn scan_braces(src: &str, span: Span, out: &mut Vec<Brace>) {
    let Some(text) = src.get(span.range()) else {
        return;
    };
    let base = span.start as usize;
    let bytes = text.as_bytes();
    let mut i = 0;
    while let Some(&c) = bytes.get(i) {
        match c {
            b'\\' => {
                // `\u{HEX}` is one escape: its braces are not braces.
                if bytes.get(i + 1) == Some(&b'u') && bytes.get(i + 2) == Some(&b'{') {
                    let close = bytes
                        .get(i + 3..)
                        .and_then(|r| r.iter().position(|&b| b == b'}'));
                    i = close.map_or(bytes.len(), |k| i + 3 + k + 1);
                } else {
                    i += 2;
                }
            }
            b'{' => {
                let mut j = i + 1;
                let ident_start = j;
                while bytes
                    .get(j)
                    .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_')
                {
                    j += 1;
                }
                let ident = text.get(ident_start..j).unwrap_or_default();
                let shaped = !ident.is_empty()
                    && ident != "_"
                    && ident
                        .as_bytes()
                        .first()
                        .is_some_and(|b| !b.is_ascii_digit())
                    && bytes.get(j) == Some(&b'}');
                let dollar = (i > 0 && bytes.get(i - 1) == Some(&b'$') && !escaped(bytes, i - 1))
                    .then(|| base + i - 1);
                if shaped {
                    out.push(Brace {
                        open: base + i,
                        close: Some(base + j),
                        end: base + j + 1,
                        name: Some(ident.to_string()),
                        dollar,
                    });
                    i = j + 1;
                } else {
                    out.push(Brace {
                        open: base + i,
                        close: None,
                        end: base + i + 1,
                        name: None,
                        dollar: None,
                    });
                    i += 1;
                }
            }
            b'}' => {
                out.push(Brace {
                    open: base + i,
                    close: None,
                    end: base + i + 1,
                    name: None,
                    dollar: None,
                });
                i += 1;
            }
            _ => i += 1,
        }
    }
}

/// Whether the byte at `at` is preceded by an odd run of backslashes.
fn escaped(bytes: &[u8], at: usize) -> bool {
    let mut k = at;
    let mut n = 0;
    while k > 0 && bytes.get(k - 1) == Some(&b'\\') {
        n += 1;
        k -= 1;
    }
    n % 2 == 1
}

/// The message of `Package::test_use`'s `code` for a use written `name`.
pub(crate) fn test_use_message(code: &str, name: &str) -> String {
    if code == "test-integration-item-forbidden" {
        format!(
            "`{name}` is declared in an integration test file, which may use the real `Io`: only integration test files may use it"
        )
    } else {
        test_item_message(name)
    }
}

/// E0801's message for a use written `name`.
fn test_item_message(name: &str) -> String {
    format!(
        "`{name}` is declared in a test file, which builds leave out: only the module's test files may use it"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Found again for each file, it cost a third of a check of thousands
    /// of modules (design 927).
    #[test]
    fn the_deepest_module_path_is_found_once_a_run() {
        let file = |m: &str| {
            let text = format!("module app.{m}\n\npub fn f() -> Int {{ 1 }}\n");
            (format!("src/{m}/f.agl"), text.into_bytes())
        };
        let src = crate::PackageSource {
            manifest: b"[package]\nname = \"app\"\n".to_vec(),
            files: ["a", "b", "c"].map(file).to_vec(),
        };
        crate::modules::DEEPEST_PATH.with(|c| c.set(0));
        assert!(crate::check_package(src).is_clean());
        assert_eq!(crate::modules::DEEPEST_PATH.with(|c| c.get()), 1);
    }

    fn names(text: &str) -> Vec<(Option<String>, bool)> {
        let mut out = Vec::new();
        scan_braces(text, Span::new(0, text.len()), &mut out);
        out.into_iter()
            .map(|b| (b.name, b.dollar.is_some()))
            .collect()
    }

    #[test]
    fn braces_skip_escapes_and_find_shapes() {
        assert_eq!(
            names(r"\{a} {b}"),
            vec![(None, false), (Some("b".into()), false)]
        );
        assert_eq!(names("${x}"), vec![(Some("x".into()), true)]);
        assert_eq!(names(r"\${x}"), vec![(Some("x".into()), false)]);
        assert_eq!(names("{3}"), vec![(None, false), (None, false)]);
        assert_eq!(names("{ a }"), vec![(None, false), (None, false)]);
        assert_eq!(names(r"\u{ab} {c}"), vec![(Some("c".into()), false)]);
        assert_eq!(names(r"line\u{a}{b}"), vec![(Some("b".into()), false)]);
    }
}
