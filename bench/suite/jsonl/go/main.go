// Command jsonl writes order records as JSON lines, parses them back and aggregates them.
package main

import (
	"cmp"
	"encoding/json"
	"fmt"
	"os"
	"slices"
	"strconv"
	"strings"
)

const modP = 1_000_000_007

// Status is an order's state.
type Status string

var statuses = [...]Status{"paid", "pending", "shipped", "cancelled", "refunded"}

const statusPaid Status = "paid"

var fragments = [...]string{
	"plain, text",
	`say "hi"`,
	`C:\tmp\new`,
	"line1\nline2",
	`{"id":7,"items":[]}`,
}

// Coupon is a discount code. The empty code is written as null.
type Coupon string

func (c Coupon) MarshalJSON() ([]byte, error) {
	if c == "" {
		return []byte("null"), nil
	}
	return json.Marshal(string(c))
}

// percentOff maps each known coupon to its discount.
var percentOff = map[Coupon]int64{"PCT05": 5, "PCT10": 10, "PCT25": 25}

type Item struct {
	SKU        string `json:"sku"`
	Qty        int64  `json:"qty"`
	PriceCents int64  `json:"price_cents"`
}

// Order is one record. A nil Coupon is absent; after parsing it also covers null.
type Order struct {
	ID       int64   `json:"id"`
	Customer string  `json:"customer"`
	Status   Status  `json:"status"`
	Note     string  `json:"note"`
	Items    []Item  `json:"items"`
	Coupon   *Coupon `json:"coupon,omitempty"`
}

type rng struct{ x int64 }

func (g *rng) r(k int64) int64 {
	g.x = (g.x*1103515245 + 12345) % (1 << 31)
	return g.x * k >> 31
}

func generate(g *rng, id int64) Order {
	o := Order{ID: id}
	o.Customer = fmt.Sprintf("c%04d", g.r(1000))
	o.Status = statuses[g.r(int64(len(statuses)))]

	parts := make([]string, g.r(4))
	for i := range parts {
		parts[i] = fragments[g.r(int64(len(fragments)))]
	}
	o.Note = strings.Join(parts, " ")

	o.Items = make([]Item, g.r(8)) // non-nil, so that no items encodes as []
	for i := range o.Items {
		sku := g.r(100000)
		qty := g.r(40)
		price := g.r(9900)
		o.Items[i] = Item{SKU: fmt.Sprintf("SKU-%05d", sku), Qty: qty, PriceCents: price + 100}
	}

	switch c := g.r(6); c {
	case 0, 1, 2:
		code := [...]Coupon{"PCT05", "PCT10", "PCT25"}[c]
		o.Coupon = &code
	case 3:
		o.Coupon = new(Coupon) // present, null
	}
	return o
}

func writeLines(n int) ([]string, error) {
	g := &rng{x: 2024}
	lines := make([]string, n)
	for i := range lines {
		b, err := json.Marshal(generate(g, int64(i)))
		if err != nil {
			return nil, fmt.Errorf("encoding record %d: %w", i, err)
		}
		lines[i] = string(b)
	}
	return lines, nil
}

func parseLines(lines []string) ([]Order, error) {
	orders := make([]Order, len(lines))
	for i, line := range lines {
		if err := json.Unmarshal([]byte(line), &orders[i]); err != nil {
			return nil, fmt.Errorf("parsing line %d: %w", i, err)
		}
	}
	return orders, nil
}

func (o *Order) valid() bool {
	return len(o.Items) > 0 && !slices.ContainsFunc(o.Items, func(it Item) bool { return it.Qty == 0 })
}

func (o *Order) net() (int64, error) {
	var pct int64
	if o.Coupon != nil {
		var ok bool
		if pct, ok = percentOff[*o.Coupon]; !ok {
			return 0, fmt.Errorf("order %d: unknown coupon %q", o.ID, *o.Coupon)
		}
	}
	var gross int64
	for _, it := range o.Items {
		gross += it.Qty * it.PriceCents
	}
	return gross * (100 - pct) / 100, nil
}

type summary struct {
	invalid, coupons, noteLen, noteEsc, ids int64
	byStatus                                map[Status]int64
	revenue                                 map[string]int64
}

func fold(h, v int64) int64 { return (h*31 + v) % modP }

func aggregate(orders []Order) (summary, error) {
	s := summary{byStatus: map[Status]int64{}, revenue: map[string]int64{}}
	for i := range orders {
		o := &orders[i]
		if !o.valid() {
			s.invalid++
			continue
		}
		if !slices.Contains(statuses[:], o.Status) {
			return s, fmt.Errorf("order %d: unknown status %q", o.ID, o.Status)
		}
		s.byStatus[o.Status]++
		s.ids = fold(s.ids, o.ID)
		s.noteLen += int64(len(o.Note))
		s.noteEsc += int64(strings.Count(o.Note, `"`) + strings.Count(o.Note, `\`) + strings.Count(o.Note, "\n"))
		if o.Coupon != nil {
			s.coupons++
		}
		if o.Status == statusPaid {
			net, err := o.net()
			if err != nil {
				return s, err
			}
			s.revenue[o.Customer] += net
		}
	}
	return s, nil
}

// top folds the ten best customers by revenue, ties broken by name.
func top(revenue map[string]int64) (int64, error) {
	type entry struct {
		customer string
		total    int64
	}
	ranked := make([]entry, 0, len(revenue))
	for c, total := range revenue {
		ranked = append(ranked, entry{c, total})
	}
	slices.SortFunc(ranked, func(a, b entry) int {
		return cmp.Or(cmp.Compare(b.total, a.total), cmp.Compare(a.customer, b.customer))
	})
	var h int64
	for _, e := range ranked[:min(10, len(ranked))] {
		number, err := strconv.ParseInt(strings.TrimPrefix(e.customer, "c"), 10, 64)
		if err != nil {
			return 0, fmt.Errorf("customer %q: %w", e.customer, err)
		}
		h = fold(fold(h, number), e.total)
	}
	return h, nil
}

func run(n int) (string, error) {
	lines, err := writeLines(n)
	if err != nil {
		return "", err
	}
	bytes := 0
	for _, line := range lines {
		bytes += len(line)
	}
	orders, err := parseLines(lines)
	if err != nil {
		return "", err
	}
	s, err := aggregate(orders)
	if err != nil {
		return "", err
	}
	topHash, err := top(s.revenue)
	if err != nil {
		return "", err
	}
	var out strings.Builder
	fmt.Fprintf(&out, "jsonl bytes=%d invalid=%d", bytes, s.invalid)
	for _, status := range statuses {
		fmt.Fprintf(&out, " %s=%d", status, s.byStatus[status])
	}
	fmt.Fprintf(&out, " coupons=%d note_len=%d note_esc=%d ids=%d customers=%d top=%d",
		s.coupons, s.noteLen, s.noteEsc, s.ids, len(s.revenue), topHash)
	return out.String(), nil
}

func main() {
	if len(os.Args) != 2 {
		fmt.Fprintln(os.Stderr, "usage: jsonl N")
		os.Exit(2)
	}
	n, err := strconv.Atoi(os.Args[1])
	if err != nil || n < 1 {
		fmt.Fprintln(os.Stderr, "jsonl: N must be a positive integer")
		os.Exit(2)
	}
	line, err := run(n)
	if err != nil {
		fmt.Fprintln(os.Stderr, "jsonl:", err)
		os.Exit(1)
	}
	fmt.Println(line)
}
