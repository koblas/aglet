# exprs: simplify and evaluate expression trees

Seed 1234. `Q = 1000003` (a prime). An expression is a sum type:

    Num(value)        value in 0 .. Q-1
    Var(index)        index in 0 .. 3
    Add(left, right)
    Mul(left, right)
    Neg(inner)

All arithmetic on values is mod Q. Products are below 2^40.

## Generate

`tree(depth)`; each of the N trees is `tree(8)`, and the generator state carries on from one tree to
the next.

1. If `depth > 0`, `k = r(10)`; if `depth = 0`, `k = r(3)`.
2. By `k`:
   - 0 or 1: a Num. Draw `c = r(4)`. If `c` is 0 the value is 0, if 1 the value is 1; otherwise draw
     `r(1000003)` and that is the value.
   - 2: a Var with index `r(4)`.
   - 3, 4 or 5: an Add. Generate all of the left child with `tree(depth - 1)`, then the right child
     with `tree(depth - 1)`.
   - 6, 7 or 8: a Mul, children the same way as Add.
   - 9: a Neg of `tree(depth - 1)`.

Build each tree as a real value of the sum type before simplifying it.

## Simplify

Rewrite until no rule applies anywhere in the tree. `a` and `b` are numbers, `e` any expression:

    Add(Num a, Num b) -> Num((a + b) mod Q)
    Add(Num 0, e)     -> e            Add(e, Num 0) -> e
    Mul(Num a, Num b) -> Num((a * b) mod Q)
    Mul(Num 0, e)     -> Num 0        Mul(e, Num 0) -> Num 0
    Mul(Num 1, e)     -> e            Mul(e, Num 1) -> e
    Neg(Num a)        -> Num((Q - a) mod Q)
    Neg(Neg(e))       -> e

No other rule: no reordering, no reassociation, no combining of variables. Every order of rewriting
ends at the same tree, so pick any strategy; one bottom-up pass that applies the rules at a node
after its children are simplified is enough. O(tree size) per tree. Keep the original tree usable:
it is measured and evaluated after simplification.

## Evaluate

mod Q, with the variables `Var 0 = 3`, `Var 1 = 1000002`, `Var 2 = 500009`, `Var 3 = 77`.
`Neg` is `(Q - v) mod Q`.

## Output

For each tree in turn: `n0` is the node count of the original (every constructor counts as 1), `n1`
the node count of the simplified tree, `v0` and `v1` the values of the original and simplified
trees, each found by evaluating that tree. Add `n0` to `before` and `n1` to `after`; if `v0 != v1`
add 1 to `mismatches` (it stays 0 when the program is right); fold `n0`, then `n1`, then `v1` into
`hash`.

    exprs before=<before> after=<after> mismatches=<mismatches> hash=<hash>

## Checks

The first tree is `Num(0)`, the second `Num(1)`; the third has 33 nodes, simplifies to 19 and
evaluates to 245490. N = 3:

    exprs before=35 after=21 mismatches=0 hash=433505647

Small N = 1000:

    exprs before=31829 after=12265 mismatches=0 hash=398216222

Full N = 250000.
