// Command goprofile runs the eight tools that the strict Go profile adds to
// the linters that already exist.
//
//	goprofile check [-json] [-only NAME,...] [DIR]
//	goprofile integrity [-json] -base COMMIT [-signoffs FILE] [DIR]
//	goprofile test [-C DIR] [GO TEST FLAGS]
//	goprofile generate -o OUT [DIR]
//	goprofile explain [CODE]
package main

import (
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"

	"goprofile/internal/boundary"
	"goprofile/internal/contract"
	"goprofile/internal/core"
	"goprofile/internal/flow"
	"goprofile/internal/integrity"
	"goprofile/internal/param"
	"goprofile/internal/policy"
	"goprofile/internal/purity"
	"goprofile/internal/sumtype"
	"goprofile/internal/taskscope"
)

// errFindings makes the program end with 1. Every other error ends it with 2.
var errFindings = errors.New("there are findings")

func main() {
	err := run(os.Args[1:], os.Stdout)
	switch {
	case errors.Is(err, errFindings):
		os.Exit(1)
	case err != nil:
		fmt.Fprintln(os.Stderr, "goprofile:", err)
		os.Exit(2)
	}
}

func run(args []string, out io.Writer) error {
	if len(args) == 0 {
		return errors.New("usage: goprofile check | integrity | test | generate | explain")
	}
	name, args := args[0], args[1:]
	switch name {
	case "check":
		return check(args, out)
	case "integrity":
		return checkIntegrity(args, out)
	case "test":
		return test(args, out)
	case "generate":
		return generate(args, out)
	case "explain":
		return explain(args, out)
	}
	return fmt.Errorf("unknown command %s", name)
}

type tool struct {
	name string
	run  func(*core.Program, *flow.Analysis) error
}

func alone(f func(*core.Program) error) func(*core.Program, *flow.Analysis) error {
	return func(p *core.Program, _ *flow.Analysis) error { return f(p) }
}

var tools = []tool{
	{"authority", alone(policy.Check)},
	{"parameter", alone(param.Check)},
	{"tasks", alone(taskscope.Check)},
	{"sums", alone(sumtype.Check)},
	{"purity", purity.Check},
	{"boundary", boundary.Check},
	{"contracts", contract.Check},
}

func directory(flags *flag.FlagSet) (string, error) {
	switch flags.NArg() {
	case 0:
		return ".", nil
	case 1:
		return flags.Arg(0), nil
	}
	return "", errors.New("too many arguments")
}

func check(args []string, out io.Writer) error {
	flags := flag.NewFlagSet("check", flag.ContinueOnError)
	asJSON := flags.Bool("json", false, "print one JSON object for each finding")
	only := flags.String("only", "", "run these tools only")
	if err := flags.Parse(args); err != nil {
		return err
	}
	dir, err := directory(flags)
	if err != nil {
		return err
	}
	chosen := tools
	if *only != "" {
		chosen = nil
		for name := range strings.SplitSeq(*only, ",") {
			i := slices.IndexFunc(tools, func(t tool) bool { return t.name == name })
			if i < 0 {
				return fmt.Errorf("unknown tool %s", name)
			}
			chosen = append(chosen, tools[i])
		}
	}
	p, err := core.Load(dir)
	if err != nil {
		return err
	}
	a := flow.Analyze(p)
	for _, t := range chosen {
		if err := t.run(p, a); err != nil {
			return fmt.Errorf("%s: %w", t.name, err)
		}
	}
	if *only == "" {
		p.ReportUnused()
	}
	return show(p.Findings(), *asJSON, out)
}

func show(findings []core.Finding, asJSON bool, out io.Writer) error {
	encoder := json.NewEncoder(out)
	encoder.SetEscapeHTML(false)
	for _, f := range findings {
		var err error
		if asJSON {
			err = encoder.Encode(f)
		} else {
			_, err = fmt.Fprintln(out, f)
		}
		if err != nil {
			return err
		}
	}
	if len(findings) > 0 {
		return errFindings
	}
	return nil
}

func checkIntegrity(args []string, out io.Writer) error {
	flags := flag.NewFlagSet("integrity", flag.ContinueOnError)
	asJSON := flags.Bool("json", false, "print one JSON object for each finding")
	base := flags.String("base", "", "the commit that the change starts from")
	signoffs := flags.String("signoffs", "", "a file outside the repository: CODE FILE NAME on each line")
	if err := flags.Parse(args); err != nil {
		return err
	}
	dir, err := directory(flags)
	if err != nil {
		return err
	}
	if *base == "" {
		return errors.New("integrity needs -base")
	}
	findings, err := integrity.Check(integrity.Options{Dir: dir, Base: *base, Signoffs: *signoffs})
	if err != nil {
		return err
	}
	return show(findings, *asJSON, out)
}

func generateInto(dir, to string, out io.Writer) error {
	p, err := core.Load(dir)
	if err != nil {
		return err
	}
	notes, err := contract.Generate(p, flow.Analyze(p), to)
	if err != nil {
		return err
	}
	if wrong := p.Findings(); len(wrong) > 0 {
		return show(wrong, false, out)
	}
	for _, n := range notes {
		if _, err := fmt.Fprintf(out, "no generated test for %s: %s\n", n.Function, n.Why); err != nil {
			return err
		}
	}
	return nil
}

func generate(args []string, out io.Writer) error {
	flags := flag.NewFlagSet("generate", flag.ContinueOnError)
	to := flags.String("o", "", "the directory to write to")
	if err := flags.Parse(args); err != nil {
		return err
	}
	dir, err := directory(flags)
	if err != nil {
		return err
	}
	if *to == "" {
		return errors.New("generate needs -o")
	}
	target, err := filepath.Abs(*to)
	if err != nil {
		return err
	}
	if err := os.MkdirAll(target, 0o777); err != nil {
		return err
	}
	return generateInto(dir, target, out)
}

// test runs go test with the contracts built into the code, together with
// their generated tests.
func test(args []string, out io.Writer) error {
	dir := "."
	if len(args) > 1 && args[0] == "-C" {
		dir, args = args[1], args[2:]
	}
	work, err := os.MkdirTemp("", "goprofile")
	if err != nil {
		return err
	}
	defer os.RemoveAll(work)
	if err := generateInto(dir, work, out); err != nil {
		return err
	}
	if len(args) == 0 {
		args = []string{"./..."}
	}
	c := exec.Command("go", append([]string{"test", "-overlay", filepath.Join(work, "overlay.json")}, args...)...)
	c.Dir, c.Stdout, c.Stderr = dir, out, os.Stderr
	err = c.Run()
	var exit *exec.ExitError
	if errors.As(err, &exit) {
		return errFindings
	}
	return err
}
