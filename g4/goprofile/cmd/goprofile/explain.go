package main

import (
	"fmt"
	"io"
	"maps"
	"slices"
)

type explanation struct {
	rule, wrong, right string
}

var explanations = map[string]explanation{
	"GP001": {"A //profile: comment must be one that exists, and an allow comment needs a code, a reason and a finding that it allows.",
		"//profile:allow GP701", "//profile:allow GP701 the table is written once and only read after"},
	"GP101": {"A package reaches only the authority that authority.toml allows it, by any path of calls.",
		"[module.\"internal/price\"]\nallow = []\n// and price.go calls a helper that calls os.ReadFile", "Read the file in a package that is allowed to, and pass in what it says."},
	"GP102": {"authority.toml allows no more than a package reaches.", "[module.\"internal/price\"]\nallow = [\"net\"]  # and nothing in it uses the network", "[module.\"internal/price\"]\nallow = []"},
	"GP103": {"authority.toml exists, and names packages and kinds that exist.", "allow = [\"files\"]", "allow = [\"fs\"]"},
	"GP201": {"Outside main and the world package, authority comes in as a parameter.",
		"func Age(b time.Time) time.Duration { return time.Since(b) }", "func Age(now, b time.Time) time.Duration { return now.Sub(b) }"},
	"GP202": {"Outside main and the world package, nobody makes a value that has authority from birth.",
		"c := &http.Client{}", "func Fetch(c *http.Client, url string) error"},
	"GP301": {"A change adds no suppression without sign-off.", "x := f() //nolint:errcheck", "x, err := f()\nif err != nil { return err }"},
	"GP302": {"A change deletes no test without sign-off.", "a commit that removes TestRounding", "a commit that fixes the code TestRounding covers"},
	"GP303": {"A change makes no test weaker without sign-off: fewer checks, inputs or expected values, or a new way to end early.",
		"t.Skip(\"flaky\")", "the test as it was, with its cause of failure fixed"},
	"GP304": {"A change removes or alters no contract without sign-off.", "a commit that drops //profile:requires n > 0", "a call that meets n > 0"},
	"GP305": {"A change edits no lint configuration, authority file or workflow without sign-off.", "a commit that disables errcheck in .golangci.yml", "a commit that handles the error"},
	"GP401": {"Goroutines start in the task package only.", "go refresh(ctx)", "task.Run(ctx, 0, func(ctx context.Context, s *task.Scope) error {\n\ts.Go(refresh)\n\treturn nil\n})"},
	"GP501": {"Every sealed interface is declared as a sum, so that gochecksumtype checks its switches.", "type Event interface{ isEvent() }", "//sumtype:decl\ntype Event interface{ isEvent() }"},
	"GP502": {"No value of a sum type is nil.", "return nil, nil", "return NoEvent{}, nil"},
	"GP503": {"Only the parse function of an enum converts to it.", "c := Color(n)", "c, err := ParseColor(n)"},
	"GP504": {"An enum only has the values of its constants.", "var c Color = 9", "var c Color = Red"},
	"GP601": {"A function marked //profile:pure is pure.", "//profile:pure\nfunc Add(xs []int) []int { xs[0]++; return xs }", "//profile:pure\nfunc Add(xs []int) []int { ys := slices.Clone(xs); ys[0]++; return ys }"},
	"GP602": {"The Error method of an error is pure, since the profile relies on that.", "func (e E) Error() string { return os.Getenv(\"LANG\") }", "func (e E) Error() string { return e.text }"},
	"GP701": {"An exported function does not return a slice, map or pointer of its caller.", "func (c *Cart) Lines() []Line { return c.lines }", "func (c *Cart) Lines() []Line { return slices.Clone(c.lines) }"},
	"GP702": {"An exported function does not keep a slice, map or pointer of its caller.", "func (c *Cart) Set(l []Line) { c.lines = l }", "func (c *Cart) Set(l []Line) { c.lines = slices.Clone(l) }"},
	"GP801": {"A contract compiles, is true or false, and calls pure functions only.", "//profile:requires order.Total", "//profile:requires order.Total > 0"},
	"GP802": {"A function returns only the errors that its errors comment has.", "//profile:errors ErrClosed\n// and the function also returns ErrFull", "//profile:errors ErrClosed, ErrFull"},
	"GP803": {"The errors comment has no error that the function never returns.", "//profile:errors ErrClosed, ErrFull\n// and nothing returns ErrFull", "//profile:errors ErrClosed"},
	"GP804": {"A function that declares its errors makes sure that it knows them.", "return s.db.Get(id) // through an interface", "if err := s.db.Get(id); err != nil { return &StoreError{err} }"},
	"GP805": {"With require_errors, every exported function that returns an error declares which.", "func Open(name string) (*Log, error)", "//profile:errors *ReadError\nfunc Open(name string) (*Log, error)"},
}

func explain(args []string, out io.Writer) error {
	codes := args
	if len(codes) == 0 {
		codes = slices.Sorted(maps.Keys(explanations))
	}
	for _, c := range codes {
		e, ok := explanations[c]
		if !ok {
			return fmt.Errorf("unknown code %s", c)
		}
		if len(args) == 0 {
			if _, err := fmt.Fprintf(out, "%s  %s\n", c, e.rule); err != nil {
				return err
			}
			continue
		}
		if _, err := fmt.Fprintf(out, "%s: %s\n\nWrong:\n%s\n\nRight:\n%s\n", c, e.rule, e.wrong, e.right); err != nil {
			return err
		}
	}
	return nil
}
