package render

import (
	"fmt"
	"strings"

	"tariff/internal/invoice"
	"tariff/internal/never"
)

// Explanation returns an invoice's lines with the steps that led to each.
//
//profile:pure
func Explanation(inv *invoice.Invoice) string {
	var out strings.Builder
	write := func(line string) {
		// A name or text from the input may end in spaces.
		out.WriteString(strings.TrimRight(line, " ") + "\n")
	}
	write("EXPLAIN " + inv.Number())
	for i, line := range inv.Lines {
		write(fmt.Sprintf("%d. %s", i+1, line.Text()))
		for _, step := range steps(line) {
			write("   " + step)
		}
	}
	return out.String()
}

func steps(line invoice.Line) []string {
	switch l := line.(type) {
	case invoice.FeeLine:
		return []string{fmt.Sprintf("fee %s x %d x %d / %d = %s",
			l.Part.Plan.Fee, l.Part.Seats, l.Part.ChargedDays, l.Part.Period.Days(), l.Amount)}
	case invoice.UsageLine:
		return usageSteps(l)
	case invoice.MinimumLine:
		return []string{
			fmt.Sprintf("minimum %s x %d / %d = %s",
				l.Part.Plan.Minimum, l.Part.ChargedDays, l.Part.Period.Days(), l.Least),
			fmt.Sprintf("usage %s", l.Used),
			fmt.Sprintf("short %s", l.Cost()),
		}
	case invoice.ExtraLine:
		return []string{fmt.Sprintf("extra %s = %s", l.On, l.Amount)}
	}
	return never.Value[[]string](line)
}

func usageSteps(l invoice.UsageLine) []string {
	var steps []string
	for _, r := range l.Usage.Records {
		steps = append(steps, fmt.Sprintf("%s %s %d", r.ID, r.On, r.Quantity))
	}
	steps = append(steps, fmt.Sprintf("%s = %d", l.Meter.Aggregation, l.Usage.Quantity))
	if l.Charge.Included != 0 {
		steps = append(steps, fmt.Sprintf("included %d x %d / %d = %d",
			l.Charge.Included, l.Part.Days, l.Part.Period.Days(), l.Usage.Allowance))
	}
	steps = append(steps, fmt.Sprintf("billable %d", l.Usage.Billable))
	for _, step := range l.Quote.Steps {
		steps = append(steps, step.String())
	}
	return steps
}
