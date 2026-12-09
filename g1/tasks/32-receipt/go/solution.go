package g1task

import (
	"fmt"
	"strings"
)

type Item struct {
	Name  string
	Price int
}

func Money(cents int) string {
	return fmt.Sprintf("%d.%02d", cents/100, cents%100)
}

func Line(label string, amount int, width int, fill string) string {
	price := Money(amount)
	gap := max(width-len(label)-len(price), 1)
	return label + strings.Repeat(fill, gap) + price
}

func PrintReceipt(console Console, items []Item, width int, discountPercent int, taxPercent int, itemized bool) (int, error) {
	subtotal := 0
	var lines []string
	for _, item := range items {
		if itemized {
			lines = append(lines, Line(item.Name, item.Price, width, "."))
		}
		subtotal += item.Price
	}
	if itemized {
		lines = append(lines, Line("subtotal", subtotal, width, " "))
	}
	discount := subtotal * discountPercent / 100
	if discountPercent > 0 {
		lines = append(lines, Line("discount", discount, width, " "))
	}
	tax := (subtotal - discount) * taxPercent / 100
	if taxPercent > 0 {
		lines = append(lines, Line("tax", tax, width, " "))
	}
	total := subtotal - discount + tax
	lines = append(lines, strings.Repeat("=", max(width, 0)), Line("total", total, width, " "))
	for _, line := range lines {
		if err := console.Print(line); err != nil {
			return 0, err
		}
	}
	return total, nil
}
