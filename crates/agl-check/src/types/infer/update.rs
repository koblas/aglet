//! The record update `Config(port: 8080, ..base)` (DOC-SPEC 7, design 934):
//! a constructor call that writes some fields and takes the others from a
//! base of the record's own type.
//!
//! The base is one more argument, whose parameter has the call's result
//! type, so the walk types it, joins over it and reports on it as it does
//! any argument. What the form itself asks for is judged here, one report
//! for each call.

use super::linear::path_names;
use super::{Callee, Def, Mode, Param, Tri, Ty, Walk, arg_label};
use crate::syntax::Ast;
use crate::types::std_sigs::StdShape;
use agl_syntax::diag::Edit;
use agl_syntax::{Applicability, Diagnostic, Keyword, Span, SyntaxKind};

/// The name of the parameter that takes an update's base: no field has it.
const BASE: &str = "..";

/// A record update whose call is open.
pub(super) struct Update {
    /// The `ArgRest`.
    base: u32,
    /// The type of every field, written or not.
    pub(super) fields: Vec<Ty>,
    /// What is wrong with the update, the first rule it breaks, reported
    /// once its base is typed.
    fault: Option<Diagnostic>,
}

/// What a call's arguments are to its callee's parameters.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ArgShape {
    Fits,
    /// They do not fit, and nothing says so yet.
    Misfit,
    /// They do not fit, and the update's own report says so.
    Reported,
}

/// The kinds of record type an update may name.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Record {
    Plain,
    /// Declared `resource type`: never updated.
    Resource,
}

/// Whether `p` takes an update's base.
pub(super) fn is_base(p: &Param) -> bool {
    p.name == BASE
}

/// Whether argument `a` is the base of an update.
pub(super) fn is_rest(ast: &Ast<'_>, a: u32) -> bool {
    ast.kind(a) == Some(SyntaxKind::ArgRest)
}

impl Walk<'_, '_> {
    /// `callee` as call `call` uses it, and whether its arguments `args`
    /// fit. An update's callee takes the written fields and the base; one
    /// whose fields are wrong takes the base alone.
    pub(super) fn call_shape(
        &mut self,
        (call, callee_node, list): (u32, u32, u32),
        callee: Callee,
        args: &[u32],
    ) -> (Callee, ArgShape) {
        let Some(&base) = args.iter().find(|&&a| is_rest(&self.ast, a)) else {
            let shape = if self.shape_fits(&callee, args) {
                ArgShape::Fits
            } else {
                ArgShape::Misfit
            };
            return (callee, shape);
        };
        let record = (self.lin.ctor_callees.contains(&callee_node))
            .then(|| self.record_kind(&callee.result))
            .flatten();
        let Some(record) = record else {
            if let Some(pc) = self.path_calls.get_mut(&call) {
                pc.shape_ok = false;
            }
            self.error(
                "call-arguments-mismatch",
                self.ast.span(base),
                format!(
                    "`{}` does not take a base: only the constructor of a record type takes `..base`, for the fields that are not written",
                    callee.name
                ),
            );
            self.feed_failed_call(&callee);
            return (callee, ArgShape::Reported);
        };
        let found = self.written_fields(&callee, args);
        let fault = match &found {
            _ if record == Record::Resource => Some(Diagnostic::error(
                "call-arguments-mismatch",
                self.ast.span(base),
                format!(
                    "`{}` is a resource type, so it has no update: a resource has one owner, and the result would share it with the base",
                    callee.name
                ),
            )),
            Err(why) => Some(Diagnostic::error(
                "call-arguments-mismatch",
                self.ast.span(list),
                format!(
                    "this update does not fit the record `{}`: {why}",
                    callee.name
                ),
            )),
            Ok(fields) if fields.len() == callee.params.len() => {
                Some(self.rest_unused(&callee, args, base))
            }
            Ok(_) => None,
        };
        self.updates.insert(
            call,
            Update {
                base,
                fields: callee.params.iter().map(|p| p.ty.clone()).collect(),
                fault,
            },
        );
        let fits = found.is_ok();
        if !fits {
            self.feed_failed_call(&callee);
        }
        let mut params = found.unwrap_or_default();
        params.push(Param {
            node: 0,
            name: BASE.to_string(),
            labeled: false,
            mode: Mode::Read,
            ty: callee.result.clone(),
        });
        let callee = Callee { params, ..callee };
        (
            callee,
            if fits {
                ArgShape::Fits
            } else {
                ArgShape::Reported
            },
        )
    }

    /// The kind of record type `t` is, `None` when it is none. A plain
    /// record whose type arguments hold a resource is reported where it is
    /// written (`resource-storage-forbidden`), so only the declaration
    /// counts.
    fn record_kind(&self, t: &Ty) -> Option<Record> {
        match self.tab.shallow(t) {
            Ty::Named(Def::Pkg { module, name }, _) => {
                let (unit, decl) = self.env.type_decl(module, &name)?;
                let ast = self.env.ast(unit)?;
                ast.node_of(decl, SyntaxKind::RecordDef)?;
                Some(if ast.has_keyword(decl, Keyword::Resource) {
                    Record::Resource
                } else {
                    Record::Plain
                })
            }
            std @ Ty::Named(Def::Std(m, t), _) => {
                let Some(StdShape::Record(_)) = self.env.std.shape(m, t) else {
                    return None;
                };
                Some(if self.env.holds_resource(&std) == Tri::Yes {
                    Record::Resource
                } else {
                    Record::Plain
                })
            }
            Ty::Named(Def::Prelude("Trap"), _) => Some(Record::Plain),
            _ => None,
        }
    }

    /// The parameters of record constructor `callee` that the arguments
    /// before the base write: some of its fields, each once, in declaration
    /// order (decision RU-4). Otherwise what is wrong.
    fn written_fields(&self, callee: &Callee, args: &[u32]) -> Result<Vec<Param>, String> {
        let params = &callee.params;
        let written = args.iter().filter(|&&a| !is_rest(&self.ast, a));
        // A record of one field takes it without a label; a capability
        // type's one part has its own.
        let bare = !params.iter().any(|p| p.labeled);
        let mut out: Vec<Param> = Vec::new();
        let mut next = 0;
        for &a in written {
            let label = arg_label(&self.ast, a);
            let at = match &label {
                None if bare && out.is_empty() => 0,
                None => {
                    return Err(if bare {
                        "it has one field".to_string()
                    } else {
                        format!(
                            "each field is written with its label, as in `{}({}: …, ..base)`",
                            callee.name,
                            params.first().map_or("", |p| p.name.as_str())
                        )
                    });
                }
                Some(l) => {
                    let Some(i) = params.iter().position(|p| p.name == *l) else {
                        return Err(format!(
                            "it has no field `{l}`; its fields are {}",
                            field_list(params)
                        ));
                    };
                    if bare {
                        return Err(format!(
                            "its one field is written without a label, as in `{}(…)`",
                            callee.name
                        ));
                    }
                    i
                }
            };
            if at < next {
                let l = label.unwrap_or_default();
                return Err(if out.iter().any(|p| p.name == l) {
                    format!("the field `{l}` is written twice")
                } else {
                    format!(
                        "fields are written in the order they are declared: {}",
                        field_list(params)
                    )
                });
            }
            next = at + 1;
            out.extend(params.get(at).cloned());
        }
        Ok(out)
    }

    /// `call-update-rest-unused` at base `base` of an update that writes
    /// every field (decision RU-1). The fix removes the base: safe when it
    /// is a place, so nothing runs in it, and the record is not generic, so
    /// it decides no type argument.
    fn rest_unused(&self, callee: &Callee, args: &[u32], base: u32) -> Diagnostic {
        let d = Diagnostic::error(
            "call-update-rest-unused",
            self.ast.span(base),
            format!(
                "every field of `{}` is written, so the base gives nothing",
                callee.name
            ),
        );
        let generic = matches!(&callee.result, Ty::Named(_, targs) if !targs.is_empty());
        let applicability = if !generic && self.names_place(base) {
            Applicability::Safe
        } else {
            Applicability::Review
        };
        match self.without_base(args, base) {
            Some(edits) => d.with_fix("remove the base", applicability, edits),
            None => d,
        }
    }

    /// Whether the base in `rest` is a name or a field path from one:
    /// evaluating it does nothing.
    fn names_place(&self, rest: u32) -> bool {
        let mut at = self.ast.nodes(rest).next();
        while let Some(n) = at {
            match self.ast.kind(n) {
                Some(SyntaxKind::NameExpr) => return true,
                Some(SyntaxKind::FieldExpr | SyntaxKind::ParenExpr) => {
                    at = self.ast.nodes(n).next();
                }
                _ => return false,
            }
        }
        false
    }

    /// The edit that takes `, ..base` out of the arguments, `None` when a
    /// comment would go with it.
    fn without_base(&self, args: &[u32], base: u32) -> Option<Vec<Edit>> {
        let before = args.iter().rev().find(|&&a| a < base)?;
        let from = self.ast.span(*before).end as usize;
        self.deletion(Span::new(from, self.ast.span(base).end as usize))
    }

    /// Reports what is wrong with the update of call `call`, its arguments
    /// typed. The report's fix removes the base or changes what it must be,
    /// so a base of another type is not a second one. `errs_at`: how many
    /// diagnostics were out when the argument list opened.
    pub(super) fn close_update(&mut self, call: u32, errs_at: usize) {
        let Some(u) = self.updates.get_mut(&call) else {
            return;
        };
        let base = u.base;
        if let Some(d) = u.fault.take() {
            self.drop_mismatches(errs_at, base);
            self.out.push(d);
        }
    }

    /// Takes back the mismatches reported since `from` at the value of
    /// `rest`.
    fn drop_mismatches(&mut self, from: usize, rest: u32) {
        let at: Vec<Span> = (self.base_values(rest).iter())
            .map(|&v| self.ast.span(v))
            .collect();
        self.take_back(from, |d| {
            d.code == "type-value-mismatch" && at.contains(&d.span)
        });
    }

    /// Takes back the diagnostics out since `from` that `gone` picks.
    /// Whether there was one. The index is read again only then.
    fn take_back(&mut self, from: usize, gone: impl Fn(&Diagnostic) -> bool) -> bool {
        let from = from.min(self.out.len());
        if !self.out.iter().skip(from).any(&gone) {
            return false;
        }
        let tail = self.out.split_off(from);
        self.out.extend(tail.into_iter().filter(|d| !gone(d)));
        self.diag_ix.borrow_mut().reset();
        true
    }

    /// The values the base in `rest` may be: its expression, and the ones
    /// a block, `if` or `match` in it ends in.
    fn base_values(&self, rest: u32) -> Vec<u32> {
        let mut out = Vec::new();
        let mut work = vec![rest];
        while let Some(n) = work.pop() {
            let v = self.tail_value(n);
            out.push(v);
            work.extend(self.branch_values(v).unwrap_or_default());
        }
        out
    }

    /// Whether an update from `value`, one of [`Self::base_values`], is
    /// always reported: `value` holds a resource. The place it comes out of
    /// may hold one that `value` does not: `c?` over `Result<Config, Conn>`
    /// is a plain record, and its update is right.
    pub(super) fn base_refused(&self, value: u32) -> bool {
        (self.resolved_ty_of(value)).is_some_and(|t| self.holds_or_may(&t, true))
    }

    /// Records the places the base in `rest`, now typed, may be, for the
    /// flow pass. One that holds a resource makes a wrong update, which has
    /// its own report, so a closure's report for capturing it, made since
    /// `errs_at`, is taken back (decision RU-3). Another use of it in the
    /// closure still has one.
    pub(super) fn note_base(&mut self, rest: u32, errs_at: usize) {
        for value in self.base_values(rest) {
            // `..c?` takes its value out of the place `c`.
            let mut v = value;
            while self.ast.kind(v) == Some(SyntaxKind::TryExpr)
                && let Some(of) = self.ast.nodes(v).next()
            {
                v = self.tail_value(of);
            }
            let Some((root, _)) = path_names(self.ast, v) else {
                continue;
            };
            self.lin.bases.insert(root, (v, value));
            let holds = self.base_refused(value);
            if holds {
                self.path_captures.retain(|c| !c.is_at(root));
            }
            let at = self.ast.span(root);
            if holds
                && self.take_back(errs_at, |d| {
                    d.span == at
                        && matches!(
                            d.code,
                            "closure-resource-capture-forbidden"
                                | "closure-capability-capture-forbidden"
                        )
                })
            {
                self.forget_capture(root);
            }
        }
    }
}

/// The names of `params` for a message.
fn field_list(params: &[Param]) -> String {
    let names: Vec<String> = params.iter().map(|p| format!("`{}`", p.name)).collect();
    names.join(", ")
}

#[cfg(test)]
mod tests {
    use crate::{PackageSource, check_package};
    use agl_syntax::diag::Applicability;

    /// `..(c)` is the place `c`, so the fix that removes it is safe. No
    /// conformance case can hold one: `agl fmt` removes the parentheses.
    #[test]
    fn a_base_in_parentheses_is_a_place() {
        let src = "module app\n\ntype One = { n: Int }\n\n\
            fn same(o: One) -> One {\n  One(1, ..(o))\n}\n";
        let report = check_package(PackageSource {
            manifest: b"[package]\nname = \"app\"\n".to_vec(),
            files: vec![("src/main.agl".to_string(), src.as_bytes().to_vec())],
        });
        let fixes: Vec<Applicability> = (report.files.iter())
            .flat_map(|f| &f.diagnostics)
            .filter(|d| d.code == "call-update-rest-unused")
            .flat_map(|d| d.fixes.iter().map(|f| f.applicability))
            .collect();
        assert_eq!(fixes, [Applicability::Safe]);
    }
}
