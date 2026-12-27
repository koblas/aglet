//! Lowering of record invariants (DOC-SPEC 12, "Type invariants"; design
//! 937). The clause runs as the `requires` of a function made for the type:
//! `Span.invariant` over the record's fields, called at each site the
//! checker did not prove, and `Span.make`, which stands for the constructor
//! as a value. So both back ends report a false one as they report a false
//! `requires`: at the call, with the values. A decode and a generator call
//! `Span.holds`, whose body is the clause. A release leaves out the first two
//! for a type that is not `pub` ([`Checks::Release`]).

use super::{Body, Cx, place_expr};
use crate::lower::mono::{self, Role};
use crate::syntax::Ast;
use crate::types::invariant::{Invariant, Proof, Record};
use crate::types::{Env, ParamId, Prim, Ty};
use agl_ir::{self as ir, Arg, Expr, Mode, Pat, Place, Stmt};
use agl_syntax::{SyntaxKind, WalkEvent};
use std::collections::HashSet;

/// Each field of record `ty` that its clause runs over, with its type: a
/// field that holds a resource is left out, unless the clause names it.
fn passed(env: &Env<'_>, inv: Invariant, ty: &Ty) -> Vec<(String, Ty)> {
    let names = env
        .ast(inv.unit)
        .map(|ast| names_in(&ast, inv.clause))
        .unwrap_or_default();
    (env.fields(ty).unwrap_or_default().into_iter())
        .filter(|(name, t)| !env.may_hold_resource(t) || names.contains(name))
        .collect()
}

/// The index of each of `fields` that clause `clause` names.
pub(in crate::lower) fn fields_read(ast: &Ast<'_>, clause: u32, fields: &[String]) -> Vec<usize> {
    let names = names_in(ast, clause);
    (fields.iter().enumerate())
        .filter(|(_, f)| names.contains(*f))
        .map(|(i, _)| i)
        .collect()
}

/// The names that expression names in clause `clause` are written with.
fn names_in(ast: &Ast<'_>, clause: u32) -> HashSet<String> {
    (ast.tree().preorder_from(clause))
        .filter_map(|e| match e {
            WalkEvent::Enter(n) if ast.kind(n) == Some(SyntaxKind::NameExpr) => ast.lower(n),
            _ => None,
        })
        .map(|t| ast.text(t).to_string())
        .collect()
}

/// The function `role` of the record type `decl` declares, named `name`, as
/// the instance `map` gives its type parameters.
pub(in crate::lower) fn record_fn(
    cx: &Cx<'_>,
    decl: u32,
    role: Role,
    name: String,
    map: Vec<(ParamId, Ty)>,
) -> ir::Func {
    let mut b = Body::new(cx);
    b.map = map;
    let loc = b.loc(decl);
    let failed = |what: &str| ir::Func {
        name: name.clone(),
        loc,
        params: Vec::new(),
        slots: 0,
        body: Expr::Unit,
        unsupported: Some(format!("internal error: {what}")),
        contract: None,
        types: None,
    };
    let unit = cx.file as usize;
    let (Some(module), Some(clause), Some(record)) = (
        cx.env.module_of(unit),
        crate::types::invariant::clause_of(&cx.ast, decl),
        cx.ast.node_of(decl, SyntaxKind::RecordDef),
    ) else {
        return failed("an invariant of no record");
    };
    let Some(cond) = b.exprs(clause).first().copied() else {
        return failed("an invariant with no clause");
    };
    let ty = b.ty(&cx.env.decl_type(module, unit, decl).0);
    let inv = Invariant { unit, decl, clause };
    let read = passed(cx.env, inv, &ty);
    let mut params = Vec::new();
    let mut shown = Vec::new();
    let mut args = Vec::new();
    for f in cx.ast.nodes(record) {
        let Some(t) = cx.ast.lower(f) else { continue };
        let field = cx.ast.text(t);
        let reads = read.iter().any(|(n, _)| n == field);
        if role == Role::Invariant && !reads {
            continue;
        }
        let slot = b.binding(f);
        let owned = role == Role::Make
            && (b.slot_tys.get(&slot)).is_none_or(|t| cx.env.may_hold_resource(t));
        params.push(ir::Param {
            slot,
            mode: if owned { Mode::Take } else { Mode::Read },
        });
        args.push(b.whole(slot, owned));
        if reads {
            shown.push((field.to_string(), slot));
        }
    }
    let cond = b.expr(cond);
    let checked = |b: &mut Body<'_, '_>, cond: Expr| {
        Some(Box::new(ir::Contract {
            requires: vec![ir::Clause {
                cond,
                text: cx.ast.one_line(cx.ast.span(clause)),
                loc: b.loc(clause),
            }],
            result: b.fresh(),
            params: shown,
            of: cx.ast.upper(decl).map(|t| cx.ast.text(t).to_string()),
            ..ir::Contract::default()
        }))
    };
    let (contract, body, ret) = match role {
        Role::Holds => (None, cond, Ty::Prim(Prim::Bool)),
        Role::Make => {
            let Some((id, targs)) = mono::member_key(cx, &ty) else {
                return failed("the constructor of no record");
            };
            let body = Expr::Construct {
                ty: id,
                targs,
                variant: None,
                args,
            };
            (checked(&mut b, cond), body, ty)
        }
        Role::Invariant | Role::Decl => (checked(&mut b, cond), Expr::Unit, Ty::Unit),
    };
    let unsupported = b.lost.then(super::lost_binding);
    let types = Some(b.frame_types(&ret));
    ir::Func {
        name,
        loc,
        params,
        slots: b.next,
        body,
        unsupported,
        contract,
        types,
    }
}

/// Whether the program checks invariant `inv` where a value is made or changed.
fn keeps(cx: &Cx<'_>, inv: Invariant) -> bool {
    let ast = cx.env.ast(inv.unit);
    ast.is_none_or(|ast| cx.checks.keeps(&ast, inv.decl))
}

/// Whether record `r` of a site is checked when the site runs.
fn runs(cx: &Cx<'_>, r: &Record) -> bool {
    r.proof != Proof::Proved && (cx.env.invariant(&r.ty)).is_none_or(|inv| keeps(cx, inv))
}

impl Body<'_, '_> {
    /// `value`, what call `n` lowers to, then the check of each record that
    /// `n` makes or changes and whose clause the checker did not prove. The
    /// call and every write-back come first (DOC-SPEC 12, "Type invariants"
    /// rule 2).
    pub(super) fn checked_call(&mut self, n: u32, value: Expr) -> Expr {
        if !self.checks_at(n) || matches!(value, Expr::Unsupported { .. }) {
            return value;
        }
        let result = self
            .facts()
            .and_then(|f| f.invariants.get(&n))
            .map_or(Ty::Unit, |c| self.ty(&c.result));
        if result == Ty::Unit {
            let mut stmts = vec![Stmt::Expr(value)];
            stmts.extend(self.checks(n, None));
            return Expr::Block { stmts, tail: None };
        }
        let slot = self.temp(&result);
        let mut stmts = vec![Stmt::Let(Pat::Bind(slot), value)];
        stmts.extend(self.checks(n, Some(slot)));
        let owned = self.cx.env.may_hold_resource(&result);
        Expr::Block {
            stmts,
            tail: Some(Box::new(self.whole(slot, owned))),
        }
    }

    /// Assignment `store`, statement `n`, then the check of each record it
    /// changes.
    pub(super) fn checked_store(&mut self, n: u32, store: Stmt) -> Stmt {
        if !self.checks_at(n) {
            return store;
        }
        let mut stmts = vec![store];
        stmts.extend(self.checks(n, None));
        Stmt::Expr(Expr::Block { stmts, tail: None })
    }

    /// The checked constructor of the one-field record that node `n` names
    /// as a value, when its type has an invariant that is checked.
    pub(super) fn checked_maker(&mut self, n: u32, owner: &Ty) -> Option<Expr> {
        let inv = self
            .cx
            .env
            .invariant(owner)
            .filter(|&i| keeps(self.cx, i))?;
        let pairs = self
            .facts()
            .and_then(|f| f.targs.get(&n))
            .map(|ps| ps.iter().map(|(p, t)| (p.clone(), self.ty(t))).collect())
            .unwrap_or_default();
        Some(
            match mono::record_fn(self.cx, inv, &self.ty(owner), Role::Make, pairs) {
                Ok(f) => Expr::Func(f),
                Err(why) => self.unsupported(n, why),
            },
        )
    }

    /// Whether site `n` checks anything when it runs.
    fn checks_at(&self, n: u32) -> bool {
        self.facts()
            .and_then(|f| f.invariants.get(&n))
            .is_some_and(|c| c.records.iter().any(|r| runs(self.cx, r)))
    }

    /// The checks site `n` runs, in order, the value it made in slot `made`.
    fn checks(&mut self, n: u32, made: Option<u32>) -> Vec<Stmt> {
        let cx = self.cx;
        let Some(checks) = self.facts().and_then(|f| f.invariants.get(&n)) else {
            return Vec::new();
        };
        (checks.records.iter())
            .filter(|r| runs(cx, r))
            .map(|r| {
                let place = match r.place {
                    Some(p) => self.place(p),
                    None => made.map(|root| Place {
                        root,
                        fields: Vec::new(),
                    }),
                };
                let ty = self.ty(&r.ty);
                let check = match place {
                    Some(place) => self.check(n, &ty, &place),
                    None => self.unsupported(n, "internal error: a check of no place".into()),
                };
                Stmt::Expr(check)
            })
            .collect()
    }

    /// The call that checks the record of type `ty` at `place`, for site `n`.
    fn check(&self, n: u32, ty: &Ty, place: &Place) -> Expr {
        let env = self.cx.env;
        let Some(inv) = env.invariant(ty) else {
            return self.unsupported(n, "internal error: a check of no invariant".into());
        };
        let pairs = mono::type_pairs(self.cx, inv, ty);
        let func = match mono::record_fn(self.cx, inv, ty, Role::Invariant, pairs) {
            Ok(f) => f,
            Err(why) => return self.unsupported(n, why),
        };
        let args = passed(env, inv, ty)
            .into_iter()
            .map(|(field, _)| {
                let mut at = place.clone();
                at.fields.push(field);
                Arg::Value(place_expr(at))
            })
            .collect();
        Expr::Call {
            func,
            args,
            loc: self.loc(n),
            proved: Box::default(),
        }
    }

    /// A slot of the innermost frame for a value of type `ty` that no
    /// binding names.
    fn temp(&mut self, ty: &Ty) -> u32 {
        let slot = self.fresh();
        match self.open.last_mut() {
            Some(o) => o.slot_tys.insert(slot, ty.clone()),
            None => self.slot_tys.insert(slot, ty.clone()),
        };
        slot
    }

    /// The value of `slot`, moved out of it when it may be a resource.
    fn whole(&self, slot: u32, owned: bool) -> Expr {
        if owned {
            Expr::Move(Place {
                root: slot,
                fields: Vec::new(),
            })
        } else {
            Expr::Local(slot)
        }
    }
}
