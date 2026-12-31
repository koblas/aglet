package authority

import "strings"

// rule is what a package's functions and variables give. Listed names have
// their own answer; the others have the package's, where "-" is none and ""
// leaves it to Capslock's map and then to the function's body.
type rule struct {
	rest   Kind
	listed map[Kind]string // kinds, comma separated, to names
}

// rules correct Capslock's map, which calls the clock, randomness, os.Exit and
// printing safe.
var rules = map[string]rule{
	"time": {rest: "-", listed: map[Kind]string{
		Clock: "Now Since Until Sleep After AfterFunc Tick NewTimer NewTicker (*Timer).Reset (*Ticker).Reset",
		Env:   "Local (Time).Local",
		FS:    "LoadLocation",
	}},
	"math/rand":      {rest: Rand, listed: map[Kind]string{"-": "New NewSource NewZipf"}},
	"math/rand/v2":   {rest: Rand, listed: map[Kind]string{"-": "New NewPCG NewChaCha8 NewZipf"}},
	"crypto/rand":    {rest: Rand},
	"hash/maphash":   {rest: "-", listed: map[Kind]string{Rand: "MakeSeed"}},
	"fmt":            {rest: "-", listed: map[Kind]string{Stdio: "Print Printf Println Scan Scanf Scanln"}},
	"log":            {rest: Stdio, listed: map[Kind]string{"-": "New", "proc,stdio": "Fatal Fatalf Fatalln", Proc: "(*Logger).Fatal (*Logger).Fatalf (*Logger).Fatalln"}},
	"log/slog":       {rest: "", listed: map[Kind]string{Stdio: "Debug DebugContext Info InfoContext Warn WarnContext Error ErrorContext Log LogAttrs Default SetDefault With SetLogLoggerLevel NewLogLogger"}},
	"flag":           {rest: Env, listed: map[Kind]string{"-": "NewFlagSet UnquoteUsage", "env,proc": "Parse"}},
	"os/user":        {rest: Env},
	"os/signal":      {rest: Proc},
	"os/exec":        {rest: Proc},
	"syscall":        {rest: Unsafe},
	"plugin":         {rest: Unsafe},
	"unsafe":         {rest: "-"},
	"reflect":        {rest: "-"},
	"testing":        {rest: "-"},
	"sync":           {rest: "-"},
	"sync/atomic":    {rest: "-"},
	"errors":         {rest: "-"},
	"runtime":        {rest: "-", listed: map[Kind]string{Env: "NumCPU NumGoroutine", Proc: "GOMAXPROCS", Stdio: "SetCPUProfileRate"}},
	"runtime/debug":  {rest: "-", listed: map[Kind]string{Proc: "SetGCPercent SetMaxStack SetMaxThreads SetMemoryLimit SetPanicOnFault SetTraceback", Stdio: "PrintStack", FS: "WriteHeapDump SetCrashOutput", Env: "ReadBuildInfo"}},
	"testing/fstest": {rest: "-"},
	"iter":           {rest: "-"},
	"go/format":      {rest: "-"},
	"go/types":       {rest: "-"},
	"go/parser":      {listed: map[Kind]string{"-": "ParseExpr ParseExprFrom"}},
	"os": {listed: map[Kind]string{
		"-":   "Expand SameFile",
		Proc:  "Exit FindProcess StartProcess",
		Stdio: "Stdin Stdout Stderr",
		Env:   "Args",
	}},
	"net/http": {listed: map[Kind]string{
		Net: "DefaultClient DefaultTransport DefaultServeMux Handle HandleFunc",
		FS:  "ServeFile",
		"-": "FileServer NewFileTransport NewFileTransportFS ServeContent TimeoutHandler NewRequest NewRequestWithContext NewServeMux StatusText CanonicalHeaderKey DetectContentType Error NotFound Redirect StripPrefix NotFoundHandler RedirectHandler MaxBytesHandler MaxBytesReader AllowQuerySemicolons SetCookie ParseHTTPVersion ParseCookie ParseSetCookie ReadRequest ReadResponse NewResponseController NewCrossOriginProtection FS HandlerFunc FileServerFS ServeFileFS ProxyURL",
	}},
	"net": {listed: map[Kind]string{
		"-": "ParseCIDR ParseIP ParseMAC JoinHostPort SplitHostPort IPv4 IPv4Mask CIDRMask Pipe TCPAddrFromAddrPort UDPAddrFromAddrPort",
	}},
}

// Rule returns what rules say of a name in a package: the kinds, or decided is
// false when they leave it open.
func Rule(pkg, name string) (kinds []Kind, decided bool) {
	r, ok := rules[pkg]
	if !ok {
		return nil, false
	}
	method := strings.HasPrefix(name, "(")
	for k, names := range r.listed {
		for n := range strings.FieldsSeq(names) {
			if n == name {
				return split(k), true
			}
		}
	}
	if r.rest == "" {
		return nil, false
	}
	if method { // a method uses what its value was given
		return nil, true
	}
	return split(r.rest), true
}

func split(k Kind) []Kind {
	if k == "-" {
		return nil
	}
	return strings.Split(k, ",")
}

// FromCapslock maps Capslock's capabilities to kinds. Reflection and the
// runtime are left out: they give no authority of their own.
var FromCapslock = map[string]Kind{
	"FILES": FS, "NETWORK": Net, "READ_SYSTEM_STATE": Env, "MODIFY_SYSTEM_STATE": Env,
	"MODIFY_SYSTEM_STATE/ENV": Env, "MODIFY_SYSTEM_STATE/CHDIR": FS, "MODIFY_SYSTEM_STATE/SIGNALS": Proc,
	"OPERATING_SYSTEM": Proc, "EXEC": Proc, "SYSTEM_CALLS": Unsafe, "CGO": Unsafe,
}
