//! Members of a value or a type (spec sections 3, 5 and 6, design 010):
//! E0199 for an unknown member of a closed type, E0220 for a method two
//! interfaces supply, E0197 for a member the use may not see, and the
//! method idioms E0028 and E0040.

use super::Walk;
use crate::items::{Item, ItemKind, Shape};
use crate::types::env::{Found, Param, Sig};
use crate::types::ty::Mode;
use crate::types::ty::{Def, Ty};
use agl_syntax::diag::{Applicability, Edit, Related};
use agl_syntax::{Diagnostic, Span, SyntaxKind, TokenKind};

/// Method names of other languages, their codes and advice (spec
/// section 14). The parser's table (`agl_syntax` `parser/idioms.rs`,
/// `advice`) holds the keyword ones, `.expect(` and `.take(`.
const METHOD_IDIOMS: &[(&str, &str, &str)] = &[
    (
        "unwrap",
        "E0028",
        "there is no `.unwrap()`: use `match`, `?` or `.or(…)`",
    ),
    ("iter", "E0040", "there is no `.iter()`: use `.seq()`"),
    (
        "collect",
        "E0040",
        "there is no `.collect()`: use `.to_list()`",
    ),
];

impl Walk<'_, '_> {
    /// The type of `base.member` for a value `base` of type `bt`.
    /// `std_origin`: `bt` is an `Unknown` that came from an unmodelled
    /// prelude or std member (decision MB-6).
    pub(super) fn value_member(
        &mut self,
        n: u32,
        bt: &Ty,
        member: &str,
        span: Span,
        std_origin: bool,
    ) -> Ty {
        let Some(mt) = self.ast.tokens(n).last() else {
            return Ty::Unknown;
        };
        // `expect` and `take` are keywords; the parser reported them.
        if matches!(
            self.ast.token(mt).map(|k| k.kind),
            Some(TokenKind::Keyword(_))
        ) {
            return Ty::Unknown;
        }
        let call = self.is_callee(n);
        match self.env.member(bt, member, call) {
            Found::Own(it) => {
                self.private_member(bt, member, &it, span);
                self.receiver_call(n, bt, member, &it, span)
            }
            Found::Iface {
                item,
                iface,
                module,
            } => {
                self.iface_private(bt, member, iface.as_ref(), module, span);
                match item {
                    Some(it) => self.receiver_call(n, bt, member, &it, span),
                    None => Ty::Unknown,
                }
            }
            Found::Field(t) => {
                if self.env.opaque(bt) && self.owner_module(bt) != Some(self.module) {
                    let tn = self.head_name(bt);
                    self.member_error(
                        bt,
                        member,
                        "E0197",
                        span,
                        format!("the fields of `{tn}` are private: the type is `pub opaque`"),
                    );
                }
                t
            }
            Found::MethodValue(own) => {
                if let Some(it) = &own {
                    self.private_member(bt, member, it, span);
                }
                let tn = self.head_name(bt);
                let msg = if own.is_some_and(|it| it.kind == ItemKind::Const) {
                    format!("`{member}` is a constant of type `{tn}`: write `{tn}.{member}`")
                } else {
                    format!(
                        "`{member}` is a method of `{tn}`, and a method is not a value: call it, `….{member}(…)`, or wrap the call in `fn(…) {{ … }}`"
                    )
                };
                self.member_error(bt, member, "E0199", span, msg);
                Ty::Unknown
            }
            Found::FieldCall => {
                let tn = self.head_name(bt);
                self.member_error(
                    bt,
                    member,
                    "E0199",
                    span,
                    format!(
                        "type `{tn}` has no method `{member}`; to call the field, write `(….{member})(…)`"
                    ),
                );
                Ty::Unknown
            }
            Found::Ambiguous(ifaces) => {
                self.ambiguous(member, &ifaces, span, false);
                Ty::Unknown
            }
            Found::Nothing => {
                self.no_member(n, bt, member, span, std_origin);
                Ty::Unknown
            }
        }
    }

    /// Nothing called `member` on `bt`: an idiom code, E0199 on a closed
    /// type, or silence on an open one.
    fn no_member(&mut self, n: u32, bt: &Ty, member: &str, span: Span, std_origin: bool) {
        // Built in on every plain data value (spec section 9).
        if member == "find_cause" {
            return;
        }
        let base = self.env.refinement_base(bt).unwrap_or_else(|| bt.clone());
        let prelude = matches!(
            base,
            Ty::Named(Def::Prelude(_) | Def::Std(..), _) | Ty::Prim(_)
        );
        if prelude || std_origin {
            // An unmodelled prelude or std member: its `Unknown` result
            // still counts for the idioms.
            self.std_unknown.insert(n);
        }
        let idiom = METHOD_IDIOMS
            .iter()
            .find(|(m, _, _)| *m == member)
            .filter(|_| self.is_callee(n));
        if let Some((_, code, msg)) = idiom
            && (prelude || std_origin || self.env.closed(bt))
        {
            // Each site is its own mistake, as in the parser.
            self.error(code, span, (*msg).to_string());
        } else if self.env.closed(bt) {
            // With its arguments: whether an impl applies depends on them.
            let tn = self.name_of(bt);
            let msg = if matches!(bt, Ty::Unit) {
                format!("`()` has no field or method `{member}`")
            } else if matches!(bt, Ty::Tuple(_)) {
                format!(
                    "type `{tn}` has no field or method `{member}`: take a tuple apart with a pattern"
                )
            } else {
                format!("type `{tn}` has no field or method `{member}`")
            };
            self.member_error(bt, member, "E0199", span, msg);
        }
    }

    /// The type of a method `it` reached through a value: its instance
    /// when it takes `self`, E0199 for an associated function.
    fn receiver_call(&mut self, n: u32, bt: &Ty, member: &str, it: &Item, span: Span) -> Ty {
        let sig = self.env.item_sig(it);
        if it.kind == ItemKind::Fn && sig.receiver.is_some() {
            if matches!(sig.receiver, Some((Mode::Mut, _))) {
                self.mut_receiver(n, member);
            }
            self.deprecated_method(bt, it, member, span);
            return self.sig_value(n, member.to_string(), &sig, Some(bt));
        }
        let tn = self.head_name(bt);
        let noun = if it.kind == ItemKind::Const {
            "a constant"
        } else {
            "an associated function"
        };
        self.member_error(
            bt,
            member,
            "E0199",
            span,
            format!("`{member}` is {noun} of type `{tn}`, not a method: write `{tn}.{member}`"),
        );
        Ty::Unknown
    }

    /// E0400 when the receiver of `….member(…)`, a `mut self` method,
    /// cannot change: its root name is frozen (the scope walk's reason),
    /// or it is a temporary (decision MC-1).
    fn mut_receiver(&mut self, n: u32, member: &str) {
        let Some(mut root) = self.ast.nodes(n).next() else {
            return;
        };
        let receiver = root;
        while matches!(
            self.ast.kind(root),
            Some(SyntaxKind::FieldExpr | SyntaxKind::ParenExpr)
        ) {
            let Some(c) = self.ast.nodes(root).next() else {
                return;
            };
            root = c;
        }
        if self.ast.kind(root) == Some(SyntaxKind::NameExpr) {
            let Some(f) = self.res.frozen.get(&root) else {
                return;
            };
            let mut d = Diagnostic::error(
                "E0400",
                self.ast.span(root),
                format!(
                    "`{}` cannot be changed by `{member}`, which takes `mut self`: {}; only a `var` or a `mut` parameter can",
                    f.name, f.why
                ),
            );
            if let Some(r) = f.related {
                d.related.push(Related {
                    span: r,
                    message: format!("`{}` is bound here", f.name),
                });
            }
            self.out.push(d);
            return;
        }
        self.error(
            "E0400",
            self.ast.span(receiver),
            format!(
                "`{member}` takes `mut self`, and this receiver is a temporary value whose change would be lost: bind it with `var` first"
            ),
        );
    }

    /// E0170 when method `it`, reached through a method call, is
    /// deprecated and its clause is usable; the safe fix renames the
    /// member (design 012).
    fn deprecated_method(&mut self, t: &Ty, it: &Item, member: &str, span: Span) {
        let Some(Some(repl)) = self.env.deps.by_decl.get(&(it.unit, it.node)) else {
            return;
        };
        // A private method used from another module already has its E0197.
        if !it.public && self.env.module_of(it.unit) != Some(self.module) {
            return;
        }
        let to = repl.name.clone();
        let tn = self.head_name(t);
        let d = Diagnostic::error(
            "E0170",
            span,
            format!("`{tn}.{member}` is deprecated: use `{tn}.{to}`"),
        )
        .with_fix(
            format!("rename the call to `{to}`"),
            Applicability::Safe,
            vec![Edit { span, replace: to }],
        );
        self.out.push(d);
    }

    /// The type of `T.member` for package type `ty` of module `m`.
    pub(super) fn type_member(
        &mut self,
        n: u32,
        m: usize,
        ty: &str,
        member: &str,
        span: Span,
    ) -> Ty {
        let t = Ty::Named(
            Def::Pkg {
                module: m,
                name: std::rc::Rc::from(ty),
            },
            Vec::new(),
        );
        // A user's own `of` in an inherent `impl` wins over the built-in.
        let own_of = self
            .env
            .table(m)
            .and_then(|tb| tb.methods.get(ty))
            .is_some_and(|ms| ms.contains_key("of"));
        if member == "of"
            && !own_of
            && let Some(of) = self.refinement_of(n, m, ty, &t)
        {
            return of;
        }
        let it = match self.env.member(&t, member, true) {
            Found::Own(it) => {
                self.private_member(&t, member, &it, span);
                it
            }
            Found::Iface {
                item,
                iface,
                module,
            } => {
                self.iface_private(&t, member, iface.as_ref(), module, span);
                let Some(it) = item else { return Ty::Unknown };
                it
            }
            Found::Ambiguous(ifaces) => {
                self.ambiguous(member, &ifaces, span, true);
                return Ty::Unknown;
            }
            _ => {
                if self.env.closed(&t) {
                    let tn = self.head_name(&t);
                    self.member_error(
                        &t,
                        member,
                        "E0199",
                        span,
                        format!("type `{tn}` has no associated function or constant `{member}`"),
                    );
                }
                return Ty::Unknown;
            }
        };
        if it.kind == ItemKind::Const {
            return self.env.const_type(&it);
        }
        let sig = self.env.item_sig(&it);
        if sig.receiver.is_none() {
            return self.sig_value(n, format!("{ty}.{member}"), &sig, None);
        }
        // One spelling for a method call (decision MB-8).
        let tn = self.head_name(&t);
        self.member_error(
            &t,
            member,
            "E0199",
            span,
            format!("`{member}` is a method of `{tn}`: call it on a value, `x.{member}(…)`"),
        );
        Ty::Unknown
    }

    /// E0197 for a method of interface `iface` that the use may not see.
    fn iface_private(
        &mut self,
        t: &Ty,
        member: &str,
        iface: Option<&Def>,
        module: usize,
        span: Span,
    ) {
        let Some(d) = iface else { return };
        if self.env.iface_visible(d, self.module) {
            return;
        }
        let iname = self.env.def_name(self.unit, d);
        let path = self.module_path(module);
        self.member_error(
            t,
            member,
            "E0197",
            span,
            format!(
                "`{member}` comes from interface `{iname}`, which is private to module `{path}`"
            ),
        );
    }

    /// E0220: `member` comes from two or more interfaces.
    /// `through_type`: reached as `T.member`, where an associated function
    /// has no receiver to choose by (decision MB-9).
    fn ambiguous(&mut self, member: &str, ifaces: &[Option<Def>], span: Span, through_type: bool) {
        // Entries whose interface does not lower share one `None`, so at
        // most one of them is here.
        let names: Vec<String> = ifaces
            .iter()
            .flatten()
            .map(|d| format!("`{}`", self.env.def_name(self.unit, d)))
            .collect();
        let first = ifaces
            .iter()
            .flatten()
            .next()
            .map(|d| self.env.def_name(self.unit, d))
            .unwrap_or_default();
        // Each call site needs its own rewrite.
        let msg = if through_type {
            format!(
                "`{member}` comes from {}, and nothing chooses between them here: rename one",
                listed(&names)
            )
        } else {
            format!(
                "`{member}` is a method of {}: call it as `{first}.{member}(…)` to choose",
                listed(&names)
            )
        };
        self.error("E0220", span, msg);
    }

    /// A type's name without its arguments.
    fn head_name(&self, t: &Ty) -> String {
        match t {
            Ty::Named(d, _) => self.env.def_name(self.unit, d),
            other => self.name_of(other),
        }
    }

    /// `R.of` for package refinement `R`: `fn(value: B) -> Option<R>`,
    /// with `B` its base (DOC-SPEC 12, design 013). `None` when `t` is no
    /// refinement, or a generic one, whose `.of` stays open.
    fn refinement_of(&mut self, n: u32, m: usize, ty: &str, t: &Ty) -> Option<Ty> {
        // A `pub opaque` refinement's `.of` from another module has the
        // walk's E0197 (decision VA-8).
        let hidden = m != self.module
            && self.env.table(m).is_some_and(|tb| {
                matches!(
                    tb.shapes.get(ty),
                    Some(Shape::Refinement { opaque: true, .. })
                )
            });
        if hidden {
            return Some(Ty::Unknown);
        }
        let (unit, decl) = self.env.type_decl(m, ty)?;
        let ast = self.env.ast(unit)?;
        if ast.node_of(decl, SyntaxKind::TypeParams).is_some() {
            return None;
        }
        let base = self.env.refinement_base(t)?;
        let sig = Sig {
            params: vec![Param {
                node: 0,
                name: "value".to_string(),
                labeled: false,
                mode: Mode::Read,
                ty: base,
            }],
            result: Ty::prelude("Option", vec![t.clone()]),
            tparams: Vec::new(),
            receiver: None,
        };
        Some(self.sig_value(n, format!("{ty}.of"), &sig, None))
    }

    /// `T.Upper` for package type `ty` of module `m`: variants are
    /// written bare (or `m.Variant`), so this is E0199 on a closed type.
    pub(super) fn type_upper_member(&mut self, m: usize, ty: &str, member: &str, span: Span) -> Ty {
        let t = Ty::Named(
            Def::Pkg {
                module: m,
                name: std::rc::Rc::from(ty),
            },
            Vec::new(),
        );
        if !self.env.closed(&t) {
            return Ty::Unknown;
        }
        let tn = self.head_name(&t);
        let own = self
            .env
            .table(m)
            .and_then(|tb| tb.ctors.get(member))
            .is_some_and(|c| {
                self.env
                    .ast(c.unit)
                    .and_then(|a| a.upper(c.owner).map(|u| a.text(u) == ty))
                    .unwrap_or(false)
            });
        let msg = if own {
            format!("a variant is not a member of its type: write `{member}`, not `{tn}.{member}`")
        } else {
            format!("type `{tn}` has no member `{member}`")
        };
        self.member_error(&t, member, "E0199", span, msg);
        Ty::Unknown
    }

    /// E0197 for an inherent method or constant that is not `pub`, used
    /// outside its module.
    fn private_member(&mut self, t: &Ty, member: &str, it: &Item, span: Span) {
        let home = self.env.module_of(it.unit);
        if it.public || home == Some(self.module) {
            return;
        }
        let tn = self.head_name(t);
        let path = home.map(|m| self.module_path(m)).unwrap_or_default();
        let noun = match it.kind {
            ItemKind::Fn => "method",
            k => k.noun(),
        };
        self.member_error(
            t,
            member,
            "E0197",
            span,
            format!(
                "`{tn}.{member}` is private to module `{path}`; mark the {noun} `pub` there to use it here"
            ),
        );
    }

    fn owner_module(&self, t: &Ty) -> Option<usize> {
        match t {
            Ty::Named(Def::Pkg { module, .. }, _) => Some(*module),
            _ => None,
        }
    }

    fn module_path(&self, m: usize) -> String {
        self.env
            .pkg
            .modules
            .get(m)
            .map(|x| x.path.clone())
            .unwrap_or_default()
    }

    /// Reports one member diagnostic per (type, member, message) per
    /// file: the same mistake about one member is one root cause.
    fn member_error(&mut self, t: &Ty, member: &str, code: &'static str, span: Span, msg: String) {
        let head = self.head_name(t);
        if self
            .member_seen
            .insert((head, member.to_string(), msg.clone()))
        {
            self.error(code, span, msg);
        }
    }
}

/// `a`, `both a and b`, or `a, b and c`.
fn listed(names: &[String]) -> String {
    match names {
        [a, b] => format!("both {a} and {b}"),
        [init @ .., last] if !init.is_empty() => format!("{} and {last}", init.join(", ")),
        _ => names.join(""),
    }
}
