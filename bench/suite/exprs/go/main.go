// Command exprs generates, simplifies and evaluates expression trees.
package main

import (
	"fmt"
	"os"
	"strconv"
)

const (
	modP      = 1_000_000_007
	modQ      = 1_000_003
	treeDepth = 8
)

var variables = [4]int64{3, 1_000_002, 500_009, 77}

// Expr is a sealed sum type: Num, Var, *Add, *Mul or *Neg.
// Trees are immutable, so a simplified tree may share subtrees with its source.
type Expr interface{ isExpr() }

type (
	Num struct{ Value int64 }
	Var struct{ Index int }
	Add struct{ Left, Right Expr }
	Mul struct{ Left, Right Expr }
	Neg struct{ Inner Expr }
)

func (Num) isExpr()  {}
func (Var) isExpr()  {}
func (*Add) isExpr() {}
func (*Mul) isExpr() {}
func (*Neg) isExpr() {}

func unknownExpr(e Expr) string { return fmt.Sprintf("unknown expression %T", e) }

type rng struct{ x int64 }

func (g *rng) r(k int64) int64 {
	g.x = (g.x*1103515245 + 12345) % (1 << 31)
	return g.x * k >> 31
}

func generate(g *rng, depth int) Expr {
	choices := int64(10)
	if depth == 0 {
		choices = 3
	}
	switch k := g.r(choices); k {
	case 0, 1:
		switch c := g.r(4); c {
		case 0, 1:
			return Num{c}
		default:
			return Num{g.r(modQ)}
		}
	case 2:
		return Var{int(g.r(4))}
	case 3, 4, 5:
		left := generate(g, depth-1)
		right := generate(g, depth-1)
		return &Add{left, right}
	case 6, 7, 8:
		left := generate(g, depth-1)
		right := generate(g, depth-1)
		return &Mul{left, right}
	default:
		return &Neg{generate(g, depth-1)}
	}
}

func isNum(e Expr, v int64) bool {
	n, ok := e.(Num)
	return ok && n.Value == v
}

// simplify rewrites bottom-up, applying the rules to already simplified children.
func simplify(e Expr) Expr {
	switch e := e.(type) {
	case Num, Var:
		return e
	case *Add:
		l, r := simplify(e.Left), simplify(e.Right)
		a, lok := l.(Num)
		b, rok := r.(Num)
		switch {
		case lok && rok:
			return Num{(a.Value + b.Value) % modQ}
		case isNum(l, 0):
			return r
		case isNum(r, 0):
			return l
		}
		return &Add{l, r}
	case *Mul:
		l, r := simplify(e.Left), simplify(e.Right)
		a, lok := l.(Num)
		b, rok := r.(Num)
		switch {
		case lok && rok:
			return Num{a.Value * b.Value % modQ}
		case isNum(l, 0) || isNum(r, 0):
			return Num{0}
		case isNum(l, 1):
			return r
		case isNum(r, 1):
			return l
		}
		return &Mul{l, r}
	case *Neg:
		switch inner := simplify(e.Inner).(type) {
		case Num:
			return Num{(modQ - inner.Value) % modQ}
		case *Neg:
			return inner.Inner
		default:
			return &Neg{inner}
		}
	default:
		panic(unknownExpr(e))
	}
}

func size(e Expr) int64 {
	switch e := e.(type) {
	case Num, Var:
		return 1
	case *Add:
		return 1 + size(e.Left) + size(e.Right)
	case *Mul:
		return 1 + size(e.Left) + size(e.Right)
	case *Neg:
		return 1 + size(e.Inner)
	default:
		panic(unknownExpr(e))
	}
}

func eval(e Expr) int64 {
	switch e := e.(type) {
	case Num:
		return e.Value
	case Var:
		return variables[e.Index]
	case *Add:
		return (eval(e.Left) + eval(e.Right)) % modQ
	case *Mul:
		return eval(e.Left) * eval(e.Right) % modQ
	case *Neg:
		return (modQ - eval(e.Inner)) % modQ
	default:
		panic(unknownExpr(e))
	}
}

func main() {
	if len(os.Args) != 2 {
		fmt.Fprintln(os.Stderr, "usage: exprs N")
		os.Exit(2)
	}
	n, err := strconv.Atoi(os.Args[1])
	if err != nil || n < 1 {
		fmt.Fprintln(os.Stderr, "exprs: N must be a positive integer")
		os.Exit(2)
	}

	g := &rng{x: 1234}
	var before, after, mismatches, hash int64
	fold := func(v int64) { hash = (hash*31 + v) % modP }
	for range n {
		tree := generate(g, treeDepth)
		simple := simplify(tree)
		n0, n1 := size(tree), size(simple)
		v0, v1 := eval(tree), eval(simple)
		before += n0
		after += n1
		if v0 != v1 {
			mismatches++
		}
		fold(n0)
		fold(n1)
		fold(v1)
	}
	fmt.Printf("exprs before=%d after=%d mismatches=%d hash=%d\n", before, after, mismatches, hash)
}
