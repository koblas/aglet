package core

import (
	"go/types"

	"golang.org/x/tools/go/ssa"
)

// IsError reports whether t is the type error.
func IsError(t types.Type) bool {
	return types.Identical(t, types.Universe.Lookup("error").Type())
}

var errorInterface = types.Universe.Lookup("error").Type().Underlying().(*types.Interface)

// ImplementsError reports whether a value of type t is an error.
func ImplementsError(t types.Type) bool { return types.Implements(t, errorInterface) }

// Sealed returns the name of an interface type that only its own package can
// implement, because it has an unexported method.
func Sealed(t types.Type) (*types.TypeName, bool) {
	named, ok := types.Unalias(t).(*types.Named)
	if !ok {
		return nil, false
	}
	i, ok := named.Underlying().(*types.Interface)
	if !ok || named.Obj().Pkg() == nil {
		return nil, false
	}
	for m := range i.Methods() {
		if !m.Exported() {
			return named.Obj(), true
		}
	}
	return nil, false
}

// Variants returns the types of a package that implement a sealed interface.
func Variants(sum *types.TypeName) []types.Type {
	i := sum.Type().Underlying().(*types.Interface)
	var out []types.Type
	scope := sum.Pkg().Scope()
	for _, name := range scope.Names() {
		tn, ok := scope.Lookup(name).(*types.TypeName)
		if !ok || tn.IsAlias() || types.IsInterface(tn.Type()) {
			continue
		}
		if named, ok := tn.Type().(*types.Named); ok && named.TypeParams().Len() > 0 {
			continue
		}
		if types.Implements(tn.Type(), i) {
			out = append(out, tn.Type())
		} else if p := types.NewPointer(tn.Type()); types.Implements(p, i) {
			out = append(out, p)
		}
	}
	return out
}

// HasRefs reports whether a value of type t can share memory with another:
// strings do not count, since nobody can change them.
func HasRefs(t types.Type) bool { return hasRefs(t, nil) }

func hasRefs(t types.Type, seen []types.Type) bool {
	for _, s := range seen {
		if s == t {
			return false
		}
	}
	seen = append(seen, t)
	switch u := t.Underlying().(type) {
	case *types.Basic:
		return u.Kind() == types.UnsafePointer
	case *types.Struct:
		for f := range u.Fields() {
			if hasRefs(f.Type(), seen) {
				return true
			}
		}
		return false
	case *types.Array:
		return hasRefs(u.Elem(), seen)
	case *types.Tuple:
		for v := range u.Variables() {
			if hasRefs(v.Type(), seen) {
				return true
			}
		}
		return false
	}
	return true
}

// Format is the methods that the fmt package can call to print a value.
// Unknown is set when the value holds an interface whose types are not known.
type Format struct {
	Methods []*types.Func
	Unknown bool
}

// FormatOf returns the methods that printing a value of type t can call,
// those of its fields and elements included. The Error method of an error is
// left out: the purity tool checks each of those on its own.
func FormatOf(t types.Type) Format {
	var out Format
	seen := make(map[types.Type]bool)
	var walk func(t types.Type)
	walk = func(t types.Type) {
		if seen[t] {
			return
		}
		seen[t] = true
		if IsError(t) {
			return
		}
		if types.IsInterface(t) {
			sum, ok := Sealed(t)
			if !ok {
				out.Unknown = true
				return
			}
			for _, v := range Variants(sum) {
				walk(v)
			}
			return
		}
		found := false
		for _, name := range []string{"Format", "GoString", "Error", "String"} {
			sel := types.NewMethodSet(t).Lookup(nil, name)
			if sel == nil {
				continue
			}
			f := sel.Obj().(*types.Func)
			if f.Signature().Results().Len() == 0 && name != "Format" {
				continue
			}
			out.Methods = append(out.Methods, f)
			found = true
		}
		if found {
			return
		}
		switch u := t.Underlying().(type) {
		case *types.Pointer:
			walk(u.Elem())
		case *types.Slice:
			walk(u.Elem())
		case *types.Array:
			walk(u.Elem())
		case *types.Map:
			walk(u.Key())
			walk(u.Elem())
		case *types.Struct:
			for f := range u.Fields() {
				walk(f.Type())
			}
		}
	}
	walk(t)
	return out
}

// Callee returns the function that a call certainly runs, or nil.
func Callee(c *ssa.CallCommon) *ssa.Function { return c.StaticCallee() }

// Object returns the declared function behind an SSA one, or nil for a
// function literal or wrapper.
func Object(f *ssa.Function) *types.Func {
	if f.Origin() != nil {
		f = f.Origin()
	}
	o, _ := f.Object().(*types.Func)
	return o
}

// VariadicElements returns the values put in the slice that a variadic call
// passes, when the call site made it, and whether that is so.
func VariadicElements(v ssa.Value) ([]ssa.Value, bool) {
	if c, ok := v.(*ssa.Const); ok && c.Value == nil {
		return nil, true
	}
	s, ok := v.(*ssa.Slice)
	if !ok {
		return nil, false
	}
	a, ok := s.X.(*ssa.Alloc)
	if !ok || a.Referrers() == nil {
		return nil, false
	}
	var out []ssa.Value
	for _, r := range *a.Referrers() {
		ia, ok := r.(*ssa.IndexAddr)
		if !ok || ia.Referrers() == nil {
			continue
		}
		for _, u := range *ia.Referrers() {
			if st, ok := u.(*ssa.Store); ok && st.Addr == ia {
				out = append(out, st.Val)
			}
		}
	}
	return out, true
}
