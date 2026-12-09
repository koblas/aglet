package g1task

import (
	"reflect"
	"testing"
)

type hiddenFakeConsole struct {
	printed []string
}

func (c *hiddenFakeConsole) ReadLine() (string, bool, error) {
	return "", false, nil
}

func (c *hiddenFakeConsole) Print(line string) error {
	c.printed = append(c.printed, line)
	return nil
}

func hiddenItems() []Item {
	return []Item{{"coffee", 350}, {"bagel", 275}, {"juice", 1005}}
}

func hiddenMoney(t *testing.T, cents int, want string) {
	t.Helper()
	if got := Money(cents); got != want {
		t.Errorf("Money(%d) = %q, want %q", cents, got, want)
	}
}

func hiddenLine(t *testing.T, label string, amount, width int, fill string, want string) {
	t.Helper()
	if got := Line(label, amount, width, fill); got != want {
		t.Errorf("Line(%q, %d, %d, %q) = %q, want %q", label, amount, width, fill, got, want)
	}
}

func hiddenReceipt(t *testing.T, console *hiddenFakeConsole, items []Item, width, discountPercent, taxPercent int, itemized bool, want int) {
	t.Helper()
	got, err := PrintReceipt(console, items, width, discountPercent, taxPercent, itemized)
	if err != nil || got != want {
		t.Errorf("PrintReceipt(%v, %d, %d, %d, %v) = %d, %v; want %d",
			items, width, discountPercent, taxPercent, itemized, got, err, want)
	}
}

func hiddenPrinted(t *testing.T, console *hiddenFakeConsole, want []string) {
	t.Helper()
	if !reflect.DeepEqual(console.printed, want) {
		t.Errorf("printed %q, want %q", console.printed, want)
	}
}

func TestMoney(t *testing.T) {
	hiddenMoney(t, 0, "0.00")
	hiddenMoney(t, 5, "0.05")
	hiddenMoney(t, 50, "0.50")
	hiddenMoney(t, 1205, "12.05")
	hiddenMoney(t, 99999, "999.99")
	hiddenMoney(t, 30000, "300.00")
}

func TestLine(t *testing.T) {
	hiddenLine(t, "coffee", 350, 16, ".", "coffee......3.50")
	hiddenLine(t, "total", 1630, 16, " ", "total      16.30")
	if got := len(Line("tax", 16, 350, "-")); got != 350 {
		t.Errorf("len(Line(\"tax\", 16, 350, \"-\")) = %d, want 350", got)
	}
	hiddenLine(t, "a", 5, 6, "_", "a_0.05")
}

func TestLineTooLongForTheWidth(t *testing.T) {
	hiddenLine(t, "espresso", 1250, 13, ".", "espresso.12.50")
	hiddenLine(t, "espresso", 1250, 5, " ", "espresso 12.50")
	hiddenLine(t, "tea", 100, 0, ".", "tea.1.00")
}

func TestItemizedReceipt(t *testing.T) {
	console := &hiddenFakeConsole{}
	hiddenReceipt(t, console, hiddenItems(), 20, 10, 8, true, 1584)
	hiddenPrinted(t, console, []string{
		"coffee..........3.50",
		"bagel...........2.75",
		"juice..........10.05",
		"subtotal       16.30",
		"discount        1.63",
		"tax             1.17",
		"====================",
		"total          15.84",
	})
}

func TestShortReceipt(t *testing.T) {
	console := &hiddenFakeConsole{}
	hiddenReceipt(t, console, hiddenItems(), 20, 10, 8, false, 1584)
	hiddenPrinted(t, console, []string{
		"discount        1.63",
		"tax             1.17",
		"====================",
		"total          15.84",
	})
}

func TestPercentsAreNotInterchangeable(t *testing.T) {
	console := &hiddenFakeConsole{}
	hiddenReceipt(t, console, hiddenItems(), 18, 8, 10, false, 1650)
	hiddenPrinted(t, console, []string{"discount      1.30", "tax           1.50", "==================", "total        16.50"})
}

func TestLinesForZeroPercentAreLeftOut(t *testing.T) {
	console := &hiddenFakeConsole{}
	hiddenReceipt(t, console, hiddenItems(), 12, 0, 25, false, 2037)
	hiddenReceipt(t, console, []Item{{"pen", 199}}, 12, 50, 0, true, 100)
	hiddenPrinted(t, console, []string{
		"tax     4.07",
		"============",
		"total  20.37",
		"pen.....1.99",
		"subtotal 1.99",
		"discount 0.99",
		"============",
		"total   1.00",
	})
}

func TestEmptyReceipt(t *testing.T) {
	console := &hiddenFakeConsole{}
	hiddenReceipt(t, console, nil, 10, 0, 0, true, 0)
	hiddenPrinted(t, console, []string{"subtotal 0.00", "==========", "total 0.00"})
}
