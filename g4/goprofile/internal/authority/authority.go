// Package authority says which functions and variables of the standard library
// give a program authority: files, network, clock, randomness, environment,
// processes and the standard streams.
//
// std.txt is that list. gen writes it, from the bodies of the standard library,
// Capslock's capability map and the rules in rules.go, so that no function is
// missed because nobody thought of it.
package authority

import (
	_ "embed"
	"go/types"
	"slices"
	"strings"
)

// Kind is a kind of authority, as authority.toml names it.
type Kind = string

// The kinds.
const (
	FS     Kind = "fs"
	Net    Kind = "net"
	Clock  Kind = "clock"
	Rand   Kind = "rand"
	Env    Kind = "env"
	Proc   Kind = "proc"
	Stdio  Kind = "stdio"
	Unsafe Kind = "unsafe" // can reach anything: cgo, system calls, assembly, plugins
)

// Kinds are all kinds.
var Kinds = []Kind{FS, Net, Clock, Rand, Env, Proc, Stdio, Unsafe}

//go:embed std.txt
var stdList string

var std = parse(stdList)

func parse(list string) map[string][]Kind {
	out := make(map[string][]Kind)
	for line := range strings.Lines(list) {
		kinds, name, ok := strings.Cut(strings.TrimSpace(line), " ")
		if ok && kinds != "#" {
			out[name] = strings.Split(kinds, ",")
		}
	}
	return out
}

// Of returns the authority that using a function or variable of the standard
// library gives. A method counts only when it reaches past the value it is
// called on to something new.
func Of(o types.Object) []Kind {
	if o == nil || o.Pkg() == nil {
		return nil
	}
	return std[Name(o)]
}

// Name returns how std.txt names a function, method or variable.
func Name(o types.Object) string {
	if f, ok := o.(*types.Func); ok {
		return f.Origin().FullName()
	}
	return o.Pkg().Path() + "." + o.Name()
}

// IsMethod reports whether o is a method.
func IsMethod(o types.Object) bool {
	f, ok := o.(*types.Func)
	return ok && f.Signature().Recv() != nil
}

// makers are types whose zero value already has authority, so that making one
// is as good as calling a function that gives it.
var makers = map[string]Kind{
	"net.Dialer": Net, "net.ListenConfig": Net, "net.Resolver": Net,
	"net/http.Client": Net, "net/http.Transport": Net, "net/http.Server": Net,
	"crypto/tls.Dialer": Net, "net/rpc.Server": Net,
	"os/exec.Cmd": Proc, "os.ProcAttr": Proc,
}

// MakerOf returns the authority that every value of type t has.
func MakerOf(t types.Type) (Kind, bool) {
	named, ok := types.Unalias(t).(*types.Named)
	if !ok || named.Obj().Pkg() == nil {
		return "", false
	}
	k, ok := makers[named.Obj().Pkg().Path()+"."+named.Obj().Name()]
	return k, ok
}

// Merge returns the sorted union of kinds.
func Merge(sets ...[]Kind) []Kind {
	out := slices.Concat(sets...)
	slices.Sort(out)
	return slices.Compact(out)
}
