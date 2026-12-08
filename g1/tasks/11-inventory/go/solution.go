package g1task

import (
	"fmt"
	"sort"
)

type Item struct {
	Sku       string
	Name      string
	Quantity  int
	ReorderAt int
	RestockTo int
}

type Inventory struct {
	Items map[string]Item
}

type StockError interface {
	error
	isStockError()
}

type DuplicateSku struct{ Sku string }

type UnknownSku struct{ Sku string }

type InvalidQuantity struct{ Quantity int }

type InsufficientStock struct {
	Sku       string
	Available int
}

func (DuplicateSku) isStockError()      {}
func (UnknownSku) isStockError()        {}
func (InvalidQuantity) isStockError()   {}
func (InsufficientStock) isStockError() {}

func (e DuplicateSku) Error() string    { return "duplicate sku " + e.Sku }
func (e UnknownSku) Error() string      { return "unknown sku " + e.Sku }
func (e InvalidQuantity) Error() string { return fmt.Sprintf("invalid quantity %d", e.Quantity) }
func (e InsufficientStock) Error() string {
	return fmt.Sprintf("only %d of %s", e.Available, e.Sku)
}

type OrderLine struct {
	Sku      string
	Quantity int
}

type ReorderLine struct {
	Sku   string
	Order int
}

func NewInventory() Inventory {
	return Inventory{Items: map[string]Item{}}
}

func AddItem(inventory *Inventory, item Item) error {
	if _, ok := inventory.Items[item.Sku]; ok {
		return DuplicateSku{item.Sku}
	}
	if item.Quantity < 0 {
		return InvalidQuantity{item.Quantity}
	}
	inventory.Items[item.Sku] = item
	return nil
}

func checked(inventory *Inventory, sku string, quantity int) (Item, error) {
	item, ok := inventory.Items[sku]
	if !ok {
		return Item{}, UnknownSku{sku}
	}
	if quantity < 1 {
		return Item{}, InvalidQuantity{quantity}
	}
	return item, nil
}

func Receive(inventory *Inventory, sku string, quantity int) (int, error) {
	item, err := checked(inventory, sku, quantity)
	if err != nil {
		return 0, err
	}
	item.Quantity += quantity
	inventory.Items[sku] = item
	return item.Quantity, nil
}

func Ship(inventory *Inventory, sku string, quantity int) (int, error) {
	item, err := checked(inventory, sku, quantity)
	if err != nil {
		return 0, err
	}
	if quantity > item.Quantity {
		return 0, InsufficientStock{sku, item.Quantity}
	}
	item.Quantity -= quantity
	inventory.Items[sku] = item
	return item.Quantity, nil
}

func ShipOrder(inventory *Inventory, lines []OrderLine) error {
	draft := Inventory{Items: make(map[string]Item, len(inventory.Items))}
	for k, v := range inventory.Items {
		draft.Items[k] = v
	}
	for _, line := range lines {
		if _, err := Ship(&draft, line.Sku, line.Quantity); err != nil {
			return err
		}
	}
	inventory.Items = draft.Items
	return nil
}

func ReorderReport(inventory Inventory) []ReorderLine {
	var out []ReorderLine
	for sku, item := range inventory.Items {
		if item.Quantity <= item.ReorderAt {
			out = append(out, ReorderLine{sku, item.RestockTo - item.Quantity})
		}
	}
	sort.Slice(out, func(i, j int) bool { return out[i].Sku < out[j].Sku })
	return out
}
