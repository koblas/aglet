//! The integer constants of a function and of the package functions it
//! names directly, which generated integers meet (DOC-SPEC 12, "Generated
//! integers"; design `1091-generated-integers.md`).

use agl_ir::walk::{children, patterns};
use agl_ir::{BinOp, ConstId, Expr, FuncId, Pat, Program, UnOp};
use std::collections::{BTreeSet, HashMap, HashSet};

/// How many operators deep [`Walk::known`] folds.
const FOLD_DEPTH: u32 = 16;

/// Each integer constant of `func`, and of each function it calls or uses
/// as a value, with the integers just below and above it: sorted, each
/// once. A constant is a literal, a pattern's literal or range end, a named
/// constant `value` gives an integer for, or `-`, `+`, `-` and `*` of these
/// (GI-1); it counts in a body, a lambda inside it, or a clause (GI-2).
pub(crate) fn of(
    prog: &Program,
    func: FuncId,
    value: &mut dyn FnMut(ConstId) -> Option<i128>,
) -> Vec<i128> {
    let mut w = Walk {
        prog,
        value,
        values: HashMap::new(),
        todo: Vec::new(),
        lambdas: HashSet::new(),
        named: BTreeSet::new(),
        found: BTreeSet::new(),
    };
    w.func(func);
    for f in std::mem::take(&mut w.named) {
        if f != func {
            w.func(f);
        }
    }
    let near = |n: &i128| [n.checked_sub(1), Some(*n), n.checked_add(1)];
    let all: BTreeSet<i128> = w.found.iter().flat_map(near).flatten().collect();
    all.into_iter().collect()
}

struct Walk<'p, 'v> {
    prog: &'p Program,
    value: &'v mut dyn FnMut(ConstId) -> Option<i128>,
    /// What `value` gave, so a constant with no value is computed once.
    values: HashMap<ConstId, Option<i128>>,
    todo: Vec<&'p Expr>,
    /// The lambdas already walked.
    lambdas: HashSet<u32>,
    /// The functions the walked ones call or use as values, in the order
    /// they are walked in.
    named: BTreeSet<FuncId>,
    found: BTreeSet<i128>,
}

impl<'p> Walk<'p, '_> {
    /// Walks `func`'s body and clauses, and the lambdas in them.
    fn func(&mut self, func: FuncId) {
        let Some(f) = self.prog.funcs.get(func as usize) else {
            return;
        };
        self.todo.push(&f.body);
        if let Some(c) = &f.contract {
            let clauses = c.requires.iter().chain(&c.ensures);
            self.todo.extend(clauses.map(|k| &k.cond));
            self.todo.extend(c.olds.iter().map(|(_, e)| e));
        }
        let mut pats = Vec::new();
        while let Some(e) = self.todo.pop() {
            match e {
                Expr::Call { func, .. } | Expr::Func(func) => {
                    self.named.insert(*func);
                }
                Expr::Closure(id) => {
                    if self.lambdas.insert(*id)
                        && let Some(l) = self.prog.lambdas.get(*id as usize)
                    {
                        pats.extend(&l.params);
                        self.todo.push(&l.body);
                    }
                }
                _ => {}
            }
            let n = self.known(e, FOLD_DEPTH);
            self.found.extend(n);
            patterns(e, &mut pats);
            self.pats(&mut pats);
            children(e, &mut self.todo);
        }
    }

    /// Takes every pattern out of `todo`, and the integers in them.
    fn pats(&mut self, todo: &mut Vec<&'p Pat>) {
        while let Some(p) = todo.pop() {
            match p {
                Pat::Int(n) => {
                    self.found.insert(*n);
                }
                Pat::Range { low, high, .. } => self.found.extend([*low, *high]),
                Pat::Tuple(ps) => todo.extend(ps),
                Pat::Is { pat, .. } | Pat::Traced { pat, .. } => todo.push(pat),
                Pat::Ctor { fields, .. } => todo.extend(fields.iter().map(|(_, p)| p)),
                Pat::Wild
                | Pat::Bind(_)
                | Pat::Str(_)
                | Pat::Bool(_)
                | Pat::Chars { .. }
                | Pat::Unit
                | Pat::Unsupported { .. } => {}
            }
        }
    }

    /// The integer `e` is, when it is a constant at most `depth` operators
    /// deep.
    fn known(&mut self, e: &Expr, depth: u32) -> Option<i128> {
        match e {
            Expr::Int(n, _) => Some(*n),
            Expr::Const(id) => {
                let value = &mut self.value;
                *self.values.entry(*id).or_insert_with(|| value(*id))
            }
            Expr::Unary {
                op: UnOp::Neg,
                expr,
                ..
            } => self.known(expr, depth.checked_sub(1)?)?.checked_neg(),
            Expr::Binary { op, lhs, rhs, .. } => {
                let fold = match op {
                    BinOp::Add => i128::checked_add,
                    BinOp::Sub => i128::checked_sub,
                    BinOp::Mul => i128::checked_mul,
                    _ => return None,
                };
                let depth = depth.checked_sub(1)?;
                fold(self.known(lhs, depth)?, self.known(rhs, depth)?)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agl_ir::{Clause, Contract, FieldKey, Func, IntTy, Lambda, Loc, Overflow, Stmt};

    fn int(n: i128) -> Expr {
        Expr::Int(n, IntTy::Int)
    }

    fn binary(op: BinOp, a: Expr, b: Expr) -> Expr {
        Expr::Binary {
            op,
            lhs: Box::new(a),
            rhs: Box::new(b),
            loc: Loc::default(),
            op_at: Loc::default(),
            overflow: Overflow::Checked,
            divisor: None,
        }
    }

    fn call(func: FuncId) -> Expr {
        Expr::Call {
            func,
            args: Vec::new(),
            loc: Loc::default(),
            proved: Box::default(),
        }
    }

    fn func(body: Expr) -> Func {
        Func {
            name: "f".into(),
            loc: Loc::default(),
            params: Vec::new(),
            slots: 0,
            body,
            unsupported: None,
            contract: None,
            types: None,
        }
    }

    /// The constants of function 0 of `funcs`, without the neighbours.
    fn constants(prog: &Program) -> Vec<i128> {
        let all = of(prog, 0, &mut |id| (id == 0).then_some(70_000));
        // Every constant of these tests is a multiple of 10.
        assert!(
            all.iter()
                .filter(|n| *n % 10 == 0)
                .all(|n| { all.contains(&(n - 1)) && all.contains(&(n + 1)) })
        );
        assert!(all.is_sorted());
        all.into_iter().filter(|n| n % 10 == 0).collect()
    }

    #[test]
    fn a_constant_folds_from_literals_names_and_three_operators() {
        let neg = Expr::Unary {
            op: UnOp::Neg,
            expr: Box::new(int(500)),
            loc: Loc::default(),
            overflow: Overflow::Checked,
        };
        let prog = Program {
            funcs: vec![func(Expr::Tuple(vec![
                binary(BinOp::Mul, int(60), int(60)),
                neg,
                binary(BinOp::Sub, Expr::Const(0), int(20)),
                binary(BinOp::Div, int(900), int(30)),
                binary(BinOp::Mul, int(i128::MAX - 7), int(100)),
                Expr::Const(1),
            ]))],
            ..Program::default()
        };
        assert_eq!(
            constants(&prog),
            [
                -500,
                20,
                30,
                60,
                100,
                500,
                900,
                3_600,
                69_980,
                70_000,
                i128::MAX - 7
            ]
        );
    }

    #[test]
    fn a_chain_too_deep_to_fold_still_gives_its_literals() {
        let mut e = int(10);
        for _ in 0..100_000 {
            e = binary(BinOp::Add, e, int(10));
        }
        let prog = Program {
            funcs: vec![func(e)],
            ..Program::default()
        };
        let want: Vec<i128> = (1..=i128::from(FOLD_DEPTH) + 1).map(|k| k * 10).collect();
        assert_eq!(constants(&prog), want);
        // Dropping the chain would recurse once per operator.
        std::mem::forget(prog);
    }

    #[test]
    fn patterns_lambdas_and_clauses_count() {
        let clause = |n| Clause {
            cond: int(n),
            text: String::new(),
            loc: Loc::default(),
        };
        let range = Pat::Range {
            low: 100,
            high: 200,
            inclusive: false,
        };
        let body = Expr::Block {
            stmts: vec![Stmt::Let(Pat::Tuple(vec![Pat::Int(40)]), Expr::Closure(0))],
            tail: Some(Box::new(Expr::Match {
                scrutinee: Box::new(Expr::Unit),
                arms: vec![(range, Expr::Unit)],
                loc: Loc::default(),
            })),
        };
        let prog = Program {
            funcs: vec![Func {
                contract: Some(Box::new(Contract {
                    requires: vec![clause(50)],
                    ensures: vec![clause(60)],
                    olds: vec![(0, int(70))],
                    result: 0,
                    params: Vec::new(),
                    of: None,
                })),
                ..func(body)
            }],
            lambdas: vec![Lambda {
                loc: Loc::default(),
                params: vec![Pat::Int(80)],
                captures: Vec::new(),
                takes: Vec::new(),
                slots: 0,
                body: int(90),
            }],
            ..Program::default()
        };
        assert_eq!(constants(&prog), [40, 50, 60, 70, 80, 90, 100, 200]);
    }

    /// An integer inside another pattern, a guard's, and a loop's.
    #[test]
    fn nested_guard_and_loop_patterns_count() {
        let some = |p| Pat::Ctor {
            name: "Some".into(),
            fields: vec![(FieldKey::Only, p)],
        };
        let body = Expr::Block {
            stmts: vec![
                Stmt::WhileSome {
                    pat: some(Pat::Int(20)),
                    value: int(30),
                    body: Expr::Unit,
                    at: Loc::default(),
                },
                Stmt::Guard {
                    pat: Pat::Int(40),
                    value: Expr::Unit,
                    error: None,
                    trace: None,
                    els: int(50),
                },
            ],
            tail: None,
        };
        let prog = Program {
            funcs: vec![func(body)],
            ..Program::default()
        };
        assert_eq!(constants(&prog), [20, 30, 40, 50]);
    }

    /// GI-2: a function called, or used as a value, is one call away; what
    /// it calls is two.
    #[test]
    fn a_function_two_calls_away_gives_none() {
        let prog = Program {
            funcs: vec![
                func(Expr::Tuple(vec![int(10), call(1), Expr::Func(2), call(0)])),
                func(Expr::Tuple(vec![int(20), call(3)])),
                func(Expr::Tuple(vec![int(30), Expr::Func(3)])),
                func(int(40)),
            ],
            ..Program::default()
        };
        assert_eq!(constants(&prog), [10, 20, 30]);
    }
}
