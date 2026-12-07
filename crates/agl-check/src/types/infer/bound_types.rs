//! Typing the refinement bounds that neither are literals nor fold
//! (DOC-SPEC 12, decision SR-G2b): each is a value of its base's root,
//! typed by the type pass under a frame that expects that root, with the
//! same steps after the walk as a file's body.

use super::{Expect, FnCx, Frame, Walk};
use crate::scope::Resolved;
use crate::types::Env;
use crate::types::refine_decl::Untyped;
use crate::types::ty::Ty;
use agl_syntax::{Diagnostic, Severity, Span, SyntaxKind, WalkEvent};

/// Which diagnostics a typing of the bounds keeps.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    /// Every one but those of the refined values inside the bounds.
    Type,
    /// Only those of the refined values inside the bounds, judged once
    /// every bound is typed and the set of bad declarations is final.
    Judge,
}

/// Types `bounds`, all of `unit`, into `out`, keeping what `phase` keeps.
/// Returns the indices into `bounds`, sorted, of those that hold a kept
/// error other than E0010, which does not make a declaration bad
/// (IV-19), or in [`Phase::Type`] a member mistake already reported.
pub(crate) fn type_bounds(
    env: &Env<'_>,
    unit: usize,
    res: &Resolved,
    bounds: &[Untyped],
    phase: Phase,
    out: &mut Vec<Diagnostic>,
) -> Vec<usize> {
    let mut scratch = Vec::new();
    let target = match phase {
        Phase::Type => &mut *out,
        Phase::Judge => {
            scratch.clone_from(out);
            &mut scratch
        }
    };
    let before = target.len();
    let Some(mut w) = Walk::new(env, unit, res, target) else {
        return Vec::new();
    };
    let ast = w.ast;
    for b in bounds {
        w.scope = env.decl_scope(unit, b.decl);
        w.fns.push((b.decl, FnCx::Other));
        // Typed as a constant's initializer is: against its annotation.
        w.frames.push(Frame {
            node: b.decl,
            kind: Some(SyntaxKind::ConstDecl),
            expect: Some(Expect::None),
            ann: Some(Ty::Prim(b.root)),
            errs_at: w.out.len(),
            ..Frame::default()
        });
        for ev in ast.tree().preorder_from(b.node) {
            match ev {
                WalkEvent::Enter(n) => w.enter(n),
                WalkEvent::Leave(n) => w.leave(n),
                WalkEvent::Token(_) => {}
            }
        }
        w.frames.pop();
        w.default_lits();
        w.fns.pop();
    }
    let judged = w.finish();
    let seen = std::mem::take(&mut w.member_seen);
    let repeats = std::mem::take(&mut w.member_repeats);
    drop(w);
    // What each phase keeps, and which spans hold its errors: the types,
    // with a member mistake made again where its one diagnostic is
    // already out (as IV-19d has it for a bare name); or the refined
    // values, judged.
    let (kept, mut errs): (&[Diagnostic], Vec<Span>) = match phase {
        Phase::Type => {
            env.bound_members.borrow_mut().insert(unit, seen);
            out.truncate(judged.max(before));
            (out.get(before..).unwrap_or_default(), repeats)
        }
        Phase::Judge => {
            let judged = scratch.split_off(judged.min(scratch.len()));
            let from = out.len();
            out.extend(judged);
            (out.get(from..).unwrap_or_default(), Vec::new())
        }
    };
    errs.extend(
        kept.iter()
            .filter(|d| d.severity == Severity::Error && d.code != "E0010")
            .map(|d| d.span),
    );
    let mut failed: Vec<usize> = errs
        .iter()
        .filter_map(|s| {
            bounds.iter().position(|b| {
                let sp = ast.span(b.node);
                sp.start <= s.start && s.end <= sp.end
            })
        })
        .collect();
    failed.sort_unstable();
    failed.dedup();
    failed
}
