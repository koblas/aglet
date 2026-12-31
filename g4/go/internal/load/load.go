// Package load reads the input files and checks them in three stages: each
// line alone, keys and references, and the events of each account in order.
package load

import (
	"cmp"
	"context"
	"fmt"
	"io/fs"
	"slices"
	"strings"
	"sync/atomic"

	"tariff/internal/account"
	"tariff/internal/catalog"
	"tariff/internal/dataset"
	"tariff/internal/problem"
	"tariff/internal/record"
	"tariff/internal/source"
	"tariff/internal/usage"
)

const (
	catalogFile  = "catalog.txt"
	accountsFile = "accounts.txt"
)

// Counts is how much an input holds. Files and Records are the usage files
// and the usage records read, repeats included.
type Counts struct {
	Catalog  catalog.Size
	Accounts int
	Alerts   int
	Events   int
	Files    int
	Records  int
	Repeats  int
}

// Load reads and checks the input files, with at most jobs usage files at
// once. It calls progress for each usage file, from several goroutines. An
// input with problems gives a *problem.ListError.
//
//profile:errors *problem.ListError, *TallyError, *source.ReadError, *task.PanicError, task.ErrExited, context.Canceled, context.DeadlineExceeded
func Load(ctx context.Context, files fs.FS, jobs int, progress func(file string)) (*dataset.Dataset, Counts, error) {
	in, err := readFiles(ctx, files, jobs, progress)
	if err != nil {
		return nil, Counts{}, err
	}
	repeats, err := in.checkReferences()
	if err != nil {
		return nil, Counts{}, err
	}
	if err := in.checkEvents(); err != nil {
		return nil, Counts{}, err
	}
	data := in.dataset()
	return data, Counts{
		Catalog:  data.Catalog.Size(),
		Accounts: len(data.Accounts),
		Alerts:   len(data.Alerts),
		Events:   len(in.events),
		Files:    in.usageFiles,
		Records:  len(in.usage),
		Repeats:  repeats,
	}, nil
}

// line is an entry and where it was read.
type line[T any] struct {
	at    problem.Position
	entry T
}

// input is the entries of all files, each in read order.
type input struct {
	catalog    []line[catalog.Entry]
	accounts   []line[account.Entry]
	events     []line[account.Event] // those of accounts, sorted by date once checked
	usage      []line[usage.Record]
	usageSet   *usage.Set
	usageFiles int
}

// readFiles is stage 1, with the reading it needs.
func readFiles(ctx context.Context, files fs.FS, jobs int, progress func(string)) (*input, error) {
	catalogText, err := source.Read(files, catalogFile)
	if err != nil {
		return nil, err
	}
	accountsText, err := source.Read(files, accountsFile)
	if err != nil {
		return nil, err
	}
	names, err := source.UsageFiles(files)
	if err != nil {
		return nil, err
	}
	const usageStart = 2 // the place of the first usage file among all files
	var tally usageTally
	usageFiles, err := source.ReadEach(ctx, files, names, jobs, func(i int, text string) parsed[usage.Record] {
		progress(names[i])
		file := parseFile(usageStart+i, names[i], text, usage.Read)
		tally.add(file)
		return file
	})
	if err != nil {
		return nil, err
	}

	catalogLines := parseFile(0, catalogFile, catalogText, catalog.Read)
	accountLines := parseFile(1, accountsFile, accountsText, account.Read)
	in := &input{
		catalog:    catalogLines.lines,
		accounts:   accountLines.lines,
		usageFiles: int(tally.files.Load()),
	}
	var usageProblems []problem.Located
	for _, file := range usageFiles {
		in.usage = append(in.usage, file.lines...)
		usageProblems = append(usageProblems, file.problems...)
	}
	if err := tally.check(len(in.usage), len(usageProblems)); err != nil {
		return nil, err
	}
	for _, l := range in.accounts {
		if event, ok := l.entry.(account.Event); ok {
			in.events = append(in.events, line[account.Event]{at: l.at, entry: event})
		}
	}
	if err := listError(slices.Concat(catalogLines.problems, accountLines.problems, usageProblems)); err != nil {
		return nil, err
	}
	return in, nil
}

// TallyError is a difference between what the workers counted and what the
// files hold, which is a defect of this program.
type TallyError struct {
	CountedRecords, CountedProblems int64
	Records, Problems               int
}

//profile:pure
func (e *TallyError) Error() string {
	return fmt.Sprintf("internal defect: counted %d usage records and %d problems, found %d and %d",
		e.CountedRecords, e.CountedProblems, e.Records, e.Problems)
}

// usageTally counts what the workers read, while they read it.
type usageTally struct {
	files, records, problems atomic.Int64
}

func (t *usageTally) add(file parsed[usage.Record]) {
	t.files.Add(1)
	t.records.Add(int64(len(file.lines)))
	t.problems.Add(int64(len(file.problems)))
}

// check compares the tally with what the files hold. A difference is a defect
// of this program.
func (t *usageTally) check(records, problems int) error {
	if t.records.Load() != int64(records) || t.problems.Load() != int64(problems) {
		return &TallyError{
			CountedRecords: t.records.Load(), CountedProblems: t.problems.Load(),
			Records: records, Problems: problems,
		}
	}
	return nil
}

// parsed is the lines of one file: those that are sound, and what is wrong
// with the others.
type parsed[T any] struct {
	lines    []line[T]
	problems []problem.Located
}

func parseFile[T any](file int, name, text string, read func(record.Record) (T, problem.Problem)) parsed[T] {
	var out parsed[T]
	for i, content := range strings.Split(text, "\n") {
		if record.IsBlank(content) {
			continue
		}
		at := problem.Position{File: file, Name: name, Line: i + 1}
		entry, wrong := parseLine(content, read)
		if wrong != nil {
			out.problems = append(out.problems, problem.Located{Position: at, Problem: wrong})
			continue
		}
		out.lines = append(out.lines, line[T]{at: at, entry: entry})
	}
	return out
}

func parseLine[T any](content string, read func(record.Record) (T, problem.Problem)) (T, problem.Problem) {
	rec, wrong := record.Parse(content)
	if wrong != nil {
		var none T
		return none, wrong
	}
	return read(rec)
}

func listError(problems []problem.Located) error {
	if len(problems) == 0 {
		return nil
	}
	problem.Sort(problems)
	return &problem.ListError{Problems: problems}
}

// referrer is an entry that may need others to exist.
type referrer interface{ References() []record.Key }

// keyed is an entry that others can refer to, or that may be there only once.
type keyed interface{ Key() record.Key }

// checkReferences is stage 2. It fills the set of usage records, and returns
// how many repeats it left out.
func (in *input) checkReferences() (repeats int, err error) {
	defined := make(map[record.Key]problem.Position)
	define := func(at problem.Position, entry any) {
		if k, ok := entry.(keyed); ok {
			if _, taken := defined[k.Key()]; !taken {
				defined[k.Key()] = at
			}
		}
	}
	for _, l := range in.catalog {
		define(l.at, l.entry)
	}
	for _, l := range in.accounts {
		define(l.at, l.entry)
	}

	var problems []problem.Located
	report := func(at problem.Position, wrong problem.Problem) {
		if wrong != nil {
			problems = append(problems, problem.Located{Position: at, Problem: wrong})
		}
	}
	for _, l := range in.catalog {
		report(l.at, checkEntry(defined, l.at, l.entry))
	}
	for _, l := range in.accounts {
		report(l.at, checkEntry(defined, l.at, l.entry))
	}
	in.usageSet = usage.NewSet()
	for _, l := range in.usage {
		switch in.usageSet.Add(l.entry) {
		case usage.Conflict:
			report(l.at, problem.ReusedUsage{ID: string(l.entry.ID)})
			continue
		case usage.Repeat:
			repeats++
		case usage.New:
		}
		report(l.at, checkEntry(defined, l.at, l.entry))
	}
	return repeats, listError(problems)
}

// checkEntry returns the first problem of an entry's key and references.
// Each key in defined has the position of the first line that defines it.
func checkEntry(defined map[record.Key]problem.Position, at problem.Position, entry referrer) problem.Problem {
	if k, ok := entry.(keyed); ok && defined[k.Key()] != at {
		return problem.DuplicateKey{Kind: k.Key().Kind, Key: k.Key().ID}
	}
	for _, key := range entry.References() {
		if _, ok := defined[key]; !ok {
			return problem.NoSuch{Kind: key.Kind, ID: key.ID}
		}
	}
	return nil
}

// checkEvents is stage 3. It leaves the events sorted by date, those of one
// date in the order of the file.
func (in *input) checkEvents() error {
	slices.SortStableFunc(in.events, func(a, b line[account.Event]) int {
		return cmp.Compare(a.entry.On, b.entry.On)
	})
	states := make(map[account.ID]*eventState)
	var problems []problem.Located
	for _, l := range in.events {
		state, ok := states[l.entry.Account]
		if !ok {
			state = &eventState{redeemed: make(map[catalog.CouponID]bool)}
			states[l.entry.Account] = state
		}
		if wrong := state.apply(l.entry.Action); wrong != nil {
			problems = append(problems, problem.Located{Position: l.at, Problem: wrong})
		}
	}
	return listError(problems)
}

// eventState is what the events of an account so far allow next.
type eventState struct {
	subscribed bool
	redeemed   map[catalog.CouponID]bool
}

// apply takes the next event. One that has a problem changes nothing.
func (s *eventState) apply(action account.Action) problem.Problem {
	switch a := action.(type) {
	case account.Subscribe:
		if s.subscribed {
			return problem.AlreadySubscribed{}
		}
		s.subscribed = true
	case account.Change:
		if !s.subscribed {
			return problem.NotSubscribed{}
		}
	case account.Cancel:
		if !s.subscribed {
			return problem.NotSubscribed{}
		}
		s.subscribed = false
	case account.Redeem:
		if s.redeemed[a.Coupon] {
			return problem.CouponRedeemed{ID: string(a.Coupon)}
		}
		s.redeemed[a.Coupon] = true
	case account.Credit, account.Extra, account.Payment:
	}
	return nil
}

// dataset puts the checked entries into the shape that the rules work on.
func (in *input) dataset() *dataset.Dataset {
	entries := make([]catalog.Entry, 0, len(in.catalog))
	for _, l := range in.catalog {
		entries = append(entries, l.entry)
	}
	data := &dataset.Dataset{
		Catalog: catalog.New(entries),
		Events:  make(map[account.ID][]account.Event),
		Usage:   in.usageSet.Log(),
	}
	for _, l := range in.accounts {
		switch e := l.entry.(type) {
		case account.Account:
			data.Accounts = append(data.Accounts, e)
		case account.Alert:
			data.Alerts = append(data.Alerts, e)
		case account.Event: // in.events has them by date
		}
	}
	slices.SortFunc(data.Accounts, func(a, b account.Account) int { return cmp.Compare(a.ID, b.ID) })
	for _, l := range in.events {
		id := l.entry.Account
		data.Events[id] = append(data.Events[id], l.entry)
	}
	return data
}
