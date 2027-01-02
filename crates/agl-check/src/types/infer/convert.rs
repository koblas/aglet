//! Conversions written as the target type applied to a value, `T(value)`
//! (spec section 4, "Lossless conversions"): E0202, and E0010 for a
//! conversion to the type the value already has. Design note 050.
//!
//! The callee registers a one-parameter callee whose result is `T`, so the
//! ordinary call check judges the shape and the call is `T` whatever the
//! argument is. The argument's type is judged when the call closes.

use super::{Callee, Expect, Walk, arg_label};
use crate::types::env::Param;
use crate::types::ty::{Mode, Origin, Prim, Ty};
use agl_syntax::diag::Edit;
use agl_syntax::{Applicability, Diagnostic, Punct, Span, SyntaxKind, TokenKind};

/// A conversion call being typed.
pub(super) struct Conversion {
    pub(super) to: Prim,
    /// The `ArgList`'s arguments with their types, once typed.
    pub(super) args: Vec<(u32, Ty)>,
    /// What the place of the call makes a literal there, read before the
    /// call's own result decides anything.
    context: Context,
}

/// What a literal would be where a conversion stands, without it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Context {
    /// Nothing expected: the literal's default type.
    Default,
    /// The whole initializer of a binding with no type written, whose
    /// name ends at this offset: the literal's default type, and the place
    /// a type can be written.
    Bind(u32),
    /// This numeric type, written or inferred already.
    Prim(Prim),
    /// Something else: a type still open, an operand (its literal takes
    /// the other operand's type), any other type.
    Other,
}

impl Walk<'_, '_> {
    /// The callee `T` of `T(value)`: a function of one number to `T`.
    pub(super) fn conversion_callee(&mut self, n: u32, to: Prim) -> Ty {
        // invariant: the callee's `CallExpr` frame is open (`is_callee`).
        let Some(call) = self.frames.last().map(|f| f.node) else {
            return Ty::Unknown;
        };
        let result = Ty::Prim(to);
        let context = self.conversion_context(to);
        self.facts.conversions.insert(n, to);
        self.conversions.insert(
            call,
            Conversion {
                to,
                args: Vec::new(),
                context,
            },
        );
        self.callees.insert(
            n,
            Callee {
                name: to.name().to_string(),
                params: vec![Param {
                    node: 0,
                    name: "value".to_string(),
                    labeled: false,
                    mode: Mode::Read,
                    ty: Ty::Unknown,
                }],
                result: result.clone(),
                targs: Vec::new(),
                // A conversion by type name takes no type arguments.
                written: Some(Vec::new()),
                decl: Vec::new(),
            },
        );
        Ty::Fn(vec![(Mode::Read, Ty::Unknown)], Box::new(result))
    }

    /// The context of the conversion to `to` whose `CallExpr` frame is the
    /// last one open. Read as the call opens: its result unifies with the
    /// expected type once its arguments are matched.
    fn conversion_context(&self, to: Prim) -> Context {
        let mut outer = self.frames.iter().rev().skip(1);
        let Some(parent) = outer.next() else {
            return Context::Default;
        };
        match parent.kind {
            Some(SyntaxKind::BinExpr | SyntaxKind::PrefixExpr) => return Context::Other,
            // The argument of a conversion to the same type stands where
            // the outer one does once that one goes, so it takes the outer
            // one's context: `let x: Int32 = Int32(Int32(3))` loses both in
            // one pass, `let v = Int32(Int32(3))` only the outer.
            Some(SyntaxKind::Arg) => {
                let call = outer
                    .find(|f| f.kind != Some(SyntaxKind::ArgList))
                    .map(|f| f.node);
                if let Some(c) = call.and_then(|c| self.conversions.get(&c))
                    && c.to == to
                {
                    return c.context;
                }
            }
            Some(SyntaxKind::LetStmt | SyntaxKind::VarStmt | SyntaxKind::ConstDecl) => {
                if let Some(end) = self.unannotated_name(parent.node) {
                    return Context::Bind(end);
                }
            }
            _ => {}
        }
        let call = self.frames.last();
        match call.and_then(|f| f.expect.as_ref()) {
            Some(Expect::Ty(t)) => match self.tab.shallow(t) {
                Ty::Prim(p) => Context::Prim(p),
                _ => Context::Other,
            },
            _ => Context::Default,
        }
    }

    /// Where the name of binding `stmt` ends, when the binding is one name
    /// with no type written: `let x = …`, `var x = …`.
    fn unannotated_name(&self, stmt: u32) -> Option<u32> {
        let mut name = None;
        for &c in self.ast.children(stmt) {
            match c {
                agl_syntax::Child::Token(t) => match self.ast.token(t).map(|k| k.kind) {
                    Some(TokenKind::Lower) if name.is_none() => name = Some(self.ast.token_span(t)),
                    Some(TokenKind::Punct(Punct::Colon)) => return None,
                    Some(TokenKind::Punct(Punct::Eq)) => break,
                    _ => {}
                },
                agl_syntax::Child::Node(m) => {
                    let simple = self.ast.kind(m) == Some(SyntaxKind::BindPat)
                        && self.ast.nodes(m).next().is_none()
                        && self.ast.tokens(m).count() == 1;
                    if !simple || name.is_some() {
                        return None;
                    }
                    name = Some(self.ast.span(m));
                }
            }
        }
        name.map(|s| s.end)
    }

    /// Keeps the arguments of the conversion whose `ArgList` closes.
    pub(super) fn conversion_args(&mut self, kids: &[(u32, Ty)]) {
        let call = self.frames.last().map(|f| f.node);
        if let Some(c) = call.and_then(|c| self.conversions.get_mut(&c)) {
            c.args = kids.to_vec();
        }
    }

    /// Judges conversion `call` once its argument is typed. `quiet` when
    /// the call or its argument already reported: one diagnostic per root
    /// cause.
    pub(super) fn judge_conversion(&mut self, call: u32, c: Conversion, quiet: bool) {
        let [(arg, at)] = c.args.as_slice() else {
            return;
        };
        if quiet || arg_label(&self.ast, *arg).is_some() {
            return;
        }
        let (arg, to) = (*arg, Ty::Prim(c.to));
        let at = self.tab.resolve(at);
        // A literal has no type of its own: the conversion gives it one,
        // as an annotation would, so its range is checked against `T`.
        if let Ty::Var(v) = self.tab.shallow(&at)
            && let Some(origin) = self.tab.origin(v)
        {
            if !origin.is_literal() {
                // Decided later in the file, as a closure parameter's type
                // is by the call that passes it: judged then, never let
                // through unjudged (a conversion is no cast).
                self.late_conversions.push((call, c));
                return;
            }
            // No literal is a `Char` but a character's own: a number there
            // is the number it is anywhere.
            if c.to == Prim::Char {
                let int = origin == Origin::IntLit;
                let own = Ty::Prim(if int { Prim::Int } else { Prim::Float });
                self.fits(&at, &own);
                self.judge_typed(call, arg, c.to, &own);
                return;
            }
            let before = self.out.len();
            if !self.fits(&at, &to) {
                let value = self.ast.nodes(arg).last().unwrap_or(arg);
                let span = self.ast.span(value);
                let text = self.ast.src.get(span.range()).unwrap_or_default();
                let decimal = !text.is_empty() && text.chars().all(|c| c.is_ascii_digit());
                if origin == Origin::IntLit && c.to.is_float() && decimal {
                    // An integer literal never takes a float type (CV-7).
                    self.error(
                        "type-value-mismatch",
                        span,
                        format!(
                            "an integer literal is not a `{}`: write it with a fraction, as \
                             `{text}.0`",
                            c.to.name()
                        ),
                    );
                } else {
                    self.mismatch(value, &to, &at);
                }
                return;
            }
            if self.out.len() > before {
                return; // E0201: the literal is the one report
            }
            // A conversion of a literal is never the way to write it: the
            // type goes on the binding or comes from the context (DOC-SPEC
            // 4, ruling #228). Where the literal is a `T` without it, the
            // fix removes it; where it stands alone as a binding's value,
            // the fix moves the type onto the binding.
            let default = if origin == Origin::IntLit {
                Prim::Int
            } else {
                Prim::Float
            };
            match c.context {
                Context::Prim(p) if p == c.to => self.same_type_conversion(call, arg, c.to),
                Context::Default | Context::Bind(_) if default == c.to => {
                    self.same_type_conversion(call, arg, c.to);
                }
                Context::Bind(end) => self.literal_conversion(call, arg, c.to, Some(end)),
                _ => self.literal_conversion(call, arg, c.to, None),
            }
            return;
        }
        self.judge_typed(call, arg, c.to, &at);
    }

    /// Judges the conversions whose argument was undecided when their call
    /// closed, now that the file is typed: E0210 for one still undecided.
    pub(super) fn late_conversions(&mut self) {
        for (call, c) in std::mem::take(&mut self.late_conversions) {
            let [(arg, at)] = c.args.as_slice() else {
                continue;
            };
            let at = self.tab.resolve(at);
            if let Ty::Var(v) = self.tab.shallow(&at) {
                // The call that left it open says nothing more (T-9d).
                self.quiet_vars.push(v);
                self.error(
                    "type-annotation-missing",
                    self.ast.span(*arg),
                    format!(
                        "cannot infer the type of the value `{}(…)` converts: annotate it, or give \
                         a type argument",
                        c.to.name()
                    ),
                );
                continue;
            }
            self.judge_typed(call, *arg, c.to, &at);
        }
    }

    /// Judges conversion `call` of argument `arg`, whose type `at` is
    /// decided, to `to`.
    fn judge_typed(&mut self, call: u32, arg: u32, target: Prim, at: &Ty) {
        let span = self.ast.span(call);
        let from = match self.tab.shallow(&self.env.root(at)) {
            Ty::Prim(p) if p.is_int() || p.is_float() || p == Prim::Char => p,
            // A literal parameter with no type has its E0210 (DOC-SPEC 5,
            // "Closures"); any other `Unknown` was reported where it arose.
            Ty::Unknown | Ty::Never | Ty::Var(_) => return,
            other => {
                let shown = self.name_of(&other);
                let takes = if target == Prim::Char {
                    "`Char.of(n)` makes a character of a code point".to_string()
                } else {
                    format!("`{}(x)` converts a number", target.name())
                };
                self.error(
                    "type-value-mismatch",
                    span,
                    format!("{takes}, and this is `{shown}`"),
                );
                return;
            }
        };
        if from == target {
            // A refinement of `T` keeps its conversion: it forgets the
            // range, and removing it would change the value's type.
            if *at == Ty::Prim(target) {
                self.same_type_conversion(call, arg, target);
            }
            return;
        }
        if !from.lossless_to(target) && !self.range_fits(at, from, target) {
            // A refinement is named as written, with the base that decides.
            let written = self.name_of(at);
            let source = if written == from.name() {
                format!("`{written}`")
            } else {
                format!("`{written}`, an `{}`,", from.name())
            };
            self.error(
                "type-conversion-lossy",
                span,
                lossy_message(&source, from, target),
            );
        }
    }

    /// A refinement counts by its range (DOC-SPEC 4): `Int32(b)` with
    /// `b: Byte` is lossless, as every `Byte` fits an `Int32`. Only an
    /// integer refinement converted to an integer type.
    fn range_fits(&self, at: &Ty, from: Prim, target: Prim) -> bool {
        if *at == Ty::Prim(from) {
            return false;
        }
        let (Some((lo, hi)), Some((min, max))) = (self.refined_range(at, 0), target.int_range())
        else {
            return false;
        };
        min <= lo && hi <= max
    }

    /// E0010 on `T(x)` where `x` is a `T`. The safe fix deletes `T(` and
    /// `)`, or only `T` when the argument is not a primary, so that it
    /// keeps its parentheses and nothing re-associates; the layout fix
    /// drops them where they are redundant.
    fn same_type_conversion(&mut self, call: u32, arg: u32, to: Prim) {
        if !self.env.format {
            return;
        }
        let edits = self.removal(call, arg, false);
        let name = to.name();
        let d = Diagnostic::error(
            "format-conversion-redundant",
            self.ast.span(call),
            format!("this value is already `{name}`, so `{name}(…)` converts nothing"),
        );
        self.push_rewrite(d, format!("remove the conversion to `{name}`"), edits);
    }

    /// E0010 on `T(literal)` where the literal would not be a `T` without
    /// it. With `bind`, the end of the name of the binding the call is the
    /// value of, the safe fix writes the type there and removes the
    /// conversion; elsewhere the type has no one place to go, and there is
    /// no fix.
    fn literal_conversion(&mut self, call: u32, arg: u32, to: Prim, bind: Option<u32>) {
        if !self.env.format {
            return;
        }
        let name = to.name();
        let d = Diagnostic::error(
            "format-literal-conversion-redundant",
            self.ast.span(call),
            format!(
                "a literal is not converted: write its type on the binding or let the context \
                 give it, as in `let x: {name} = …`"
            ),
        );
        let edits = bind.and_then(|end| {
            let mut edits = vec![Edit {
                span: Span::new(end as usize, end as usize),
                replace: format!(": {name}"),
            }];
            edits.extend(self.removal(call, arg, true)?);
            Some(edits)
        });
        self.push_rewrite(d, format!("write `{name}` on the binding"), edits);
    }

    /// Reports `d`, with `edits`, when there are any, as its safe fix.
    pub(super) fn push_rewrite(
        &mut self,
        mut d: Diagnostic,
        title: String,
        edits: Option<Vec<Edit>>,
    ) {
        if let Some(edits) = edits {
            d = d.with_fix(title, Applicability::Safe, edits);
        }
        self.out.push(d);
    }

    /// The edits that remove the conversion `call` around its argument
    /// `arg`; `None` when a comment stands where they would delete.
    /// `whole` when the call is a binding's whole value, so the argument
    /// needs no parentheses whatever it is.
    fn removal(&self, call: u32, arg: u32, whole: bool) -> Option<Vec<Edit>> {
        let callee = self.ast.nodes(call).next()?;
        let value = self.ast.nodes(arg).last()?;
        let (call_span, callee_span, value_span) = (
            self.ast.span(call),
            self.ast.span(callee),
            self.ast.span(value),
        );
        let primary = whole
            || matches!(
                self.ast.kind(value),
                Some(
                    SyntaxKind::NameExpr
                        | SyntaxKind::Literal
                        | SyntaxKind::StringLit
                        | SyntaxKind::UnitExpr
                        | SyntaxKind::ParenExpr
                        | SyntaxKind::TupleExpr
                        | SyntaxKind::ListExpr
                        | SyntaxKind::FieldExpr
                        | SyntaxKind::CallExpr
                        | SyntaxKind::TryExpr
                )
            );
        // Only delimiters and spaces go with the parentheses: a comment
        // inside them keeps them, so nothing written is lost.
        let bare = |from: u32, to: u32| {
            self.ast
                .src
                .get(from as usize..to as usize)
                .is_some_and(|t| t.chars().all(|c| c.is_whitespace() || "(),".contains(c)))
        };
        if primary && bare(callee_span.end, value_span.start) && bare(value_span.end, call_span.end)
        {
            Some(vec![
                delete(callee_span.start, value_span.start),
                delete(value_span.end, call_span.end),
            ])
        } else {
            self.keep_parens(callee_span, value_span.end, call_span.end)
        }
    }

    /// The edits that remove the type name `callee` and keep the
    /// parentheses, with the argument's trailing comma, which would make
    /// them a tuple. Line comments may stand between the argument and `)`
    /// (CV-F): they stay inside the parentheses, so the layout fix settles in one
    /// pass. `None` when anything else stands there.
    fn keep_parens(&self, callee: Span, value_end: u32, call_end: u32) -> Option<Vec<Edit>> {
        let after = self.ast.src.get(value_end as usize..call_end as usize)?;
        let mut edits = vec![delete(callee.start, callee.end)];
        let mut comma = false;
        let mut rest = after;
        loop {
            let trimmed = rest.trim_start();
            let at = value_end + u32::try_from(after.len() - trimmed.len()).ok()?;
            if trimmed.starts_with(')') {
                return Some(edits);
            } else if trimmed.starts_with(',') && !comma {
                comma = true;
                edits.push(delete(at, at + 1));
                rest = trimmed.get(1..)?;
            } else if trimmed.starts_with("//")
                && !(trimmed.starts_with("///") && !trimmed.starts_with("////"))
            {
                rest = trimmed.split_once('\n')?.1;
            } else {
                return None;
            }
        }
    }
}

fn delete(start: u32, end: u32) -> Edit {
    Edit {
        span: Span::new(start as usize, end as usize),
        replace: String::new(),
    }
}

/// E0202's message: the pair, and the named forms that say what happens
/// to a value that does not fit (decision CV-6).
fn lossy_message(source: &str, from: Prim, to: Prim) -> String {
    let t = to.name();
    if to == Prim::Char {
        let first = match from {
            Prim::Int => "",
            Prim::UInt64 => "; it takes an `Int`, and `n.to_int()` returns an `Option<Int>`",
            Prim::Float => "; it takes an `Int`, and `x.round()` returns an `Option<Int>`",
            Prim::Float32 => "; it takes an `Int`, and `Float(x).round()` returns an `Option<Int>`",
            _ => "; it takes an `Int`, so convert with `n.to_int()`",
        };
        return format!(
            "{source} to `Char` can fail, as not every number is a character: write \
             `Char.of(n)`, which returns an `Option<Char>`{first}"
        );
    }
    let head = format!("{source} to `{t}` can lose information");
    if from == Prim::Char {
        return if to.is_float() {
            format!("{head}: go through its code point, `Int(c)`")
        } else {
            format!(
                "{head}: write `{t}.of(Int(c))`, which returns an `Option`, or \
                 `{t}.truncate(Int(c))`, which keeps the low bits"
            )
        };
    }
    if to.is_float() {
        let form = match (from.is_float(), to) {
            (true, _) => format!("`{t}.nearest(x)`, the nearest value"),
            (false, Prim::Float) => "`n.to_float()`, the nearest value".to_string(),
            (false, _) => format!("`{t}.nearest(n.to_float())`, the nearest value"),
        };
        return format!("{head}: write {form}");
    }
    let named = format!(
        "`{t}.of(n)`, which returns an `Option`, or `{t}.truncate(n)`, which keeps the low bits"
    );
    match from {
        Prim::Int => format!("{head}: write {named}"),
        Prim::UInt64 => format!(
            "{head}: write {named}; both take an `Int`, and `n.to_int()` on a `UInt64` returns \
             an `Option<Int>`"
        ),
        Prim::Float => format!(
            "{head}: round it first with `x.round()`, which returns an `Option<Int>`, then \
             write {named}"
        ),
        Prim::Float32 => format!(
            "{head}: round it first with `Float(x).round()`, which returns an `Option<Int>`, \
             then write {named}"
        ),
        _ => format!("{head}: write {named}; both take an `Int`, so convert with `n.to_int()`"),
    }
}
