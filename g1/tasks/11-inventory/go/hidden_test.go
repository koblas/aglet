package g1task

import (
	"reflect"
	"testing"
)

func hiddenStocked(t *testing.T) Inventory {
	t.Helper()
	inventory := NewInventory()
	items := []Item{
		{Sku: "C-3", Name: "washer", Quantity: 0, ReorderAt: 10, RestockTo: 50},
		{Sku: "A-1", Name: "bolt", Quantity: 100, ReorderAt: 20, RestockTo: 200},
		{Sku: "B-2", Name: "nut", Quantity: 5, ReorderAt: 5, RestockTo: 20},
	}
	for _, item := range items {
		if err := AddItem(&inventory, item); err != nil {
			t.Fatalf("setup: AddItem(%v) = %v", item, err)
		}
	}
	return inventory
}

func hiddenReport(t *testing.T, inventory Inventory, want []ReorderLine) {
	t.Helper()
	got := ReorderReport(inventory)
	if len(got) == 0 && len(want) == 0 {
		return
	}
	if !reflect.DeepEqual(got, want) {
		t.Errorf("ReorderReport = %v, want %v", got, want)
	}
}

func hiddenErr(t *testing.T, err error, want error) {
	t.Helper()
	if !reflect.DeepEqual(err, want) {
		t.Errorf("error = %#v, want %#v", err, want)
	}
}

func hiddenQty(t *testing.T, got int, err error, want int) {
	t.Helper()
	if err != nil || got != want {
		t.Errorf("got %v, %v; want %v", got, err, want)
	}
}

func TestAddAndReport(t *testing.T) {
	hiddenReport(t, hiddenStocked(t), []ReorderLine{{"B-2", 15}, {"C-3", 50}})
	hiddenReport(t, NewInventory(), nil)
}

func TestAddItemErrors(t *testing.T) {
	inventory := hiddenStocked(t)
	err := AddItem(&inventory, Item{Sku: "A-1", Name: "bolt", Quantity: -1, ReorderAt: 0, RestockTo: 1})
	hiddenErr(t, err, DuplicateSku{"A-1"})
	err = AddItem(&inventory, Item{Sku: "D-4", Name: "pin", Quantity: -1, ReorderAt: 0, RestockTo: 1})
	hiddenErr(t, err, InvalidQuantity{-1})
	hiddenReport(t, inventory, []ReorderLine{{"B-2", 15}, {"C-3", 50}})
}

func TestReceive(t *testing.T) {
	inventory := hiddenStocked(t)
	got, err := Receive(&inventory, "A-1", 50)
	hiddenQty(t, got, err, 150)
	got, err = Receive(&inventory, "C-3", 10)
	hiddenQty(t, got, err, 10)
	hiddenReport(t, inventory, []ReorderLine{{"B-2", 15}, {"C-3", 40}})
}

func TestReceiveErrors(t *testing.T) {
	inventory := hiddenStocked(t)
	_, err := Receive(&inventory, "Z-9", 0)
	hiddenErr(t, err, UnknownSku{"Z-9"})
	_, err = Receive(&inventory, "A-1", 0)
	hiddenErr(t, err, InvalidQuantity{0})
	_, err = Receive(&inventory, "A-1", -4)
	hiddenErr(t, err, InvalidQuantity{-4})
}

func TestShip(t *testing.T) {
	inventory := hiddenStocked(t)
	got, err := Ship(&inventory, "A-1", 80)
	hiddenQty(t, got, err, 20)
	got, err = Ship(&inventory, "B-2", 5)
	hiddenQty(t, got, err, 0)
	hiddenReport(t, inventory, []ReorderLine{{"A-1", 180}, {"B-2", 20}, {"C-3", 50}})
}

func TestShipErrors(t *testing.T) {
	inventory := hiddenStocked(t)
	_, err := Ship(&inventory, "B-2", 6)
	hiddenErr(t, err, InsufficientStock{"B-2", 5})
	_, err = Ship(&inventory, "C-3", 1)
	hiddenErr(t, err, InsufficientStock{"C-3", 0})
	_, err = Ship(&inventory, "b-2", 1)
	hiddenErr(t, err, UnknownSku{"b-2"})
	_, err = Ship(&inventory, "B-2", -1)
	hiddenErr(t, err, InvalidQuantity{-1})
	got, err := Ship(&inventory, "B-2", 5)
	hiddenQty(t, got, err, 0)
}

func TestShipOrder(t *testing.T) {
	inventory := hiddenStocked(t)
	hiddenErr(t, ShipOrder(&inventory, []OrderLine{{"A-1", 30}, {"B-2", 2}, {"A-1", 50}}), nil)
	hiddenReport(t, inventory, []ReorderLine{{"A-1", 180}, {"B-2", 17}, {"C-3", 50}})
	hiddenErr(t, ShipOrder(&inventory, nil), nil)
}

func TestShipOrderIsAllOrNothing(t *testing.T) {
	inventory := hiddenStocked(t)
	err := ShipOrder(&inventory, []OrderLine{{"B-2", 1}, {"A-1", 60}, {"A-1", 50}})
	hiddenErr(t, err, InsufficientStock{"A-1", 40})
	hiddenReport(t, inventory, []ReorderLine{{"B-2", 15}, {"C-3", 50}})
	got, err := Ship(&inventory, "A-1", 100)
	hiddenQty(t, got, err, 0)
}

func TestShipOrderFirstErrorWins(t *testing.T) {
	inventory := hiddenStocked(t)
	err := ShipOrder(&inventory, []OrderLine{{"A-1", 1}, {"Q", 1}, {"B-2", 0}})
	hiddenErr(t, err, UnknownSku{"Q"})
	err = ShipOrder(&inventory, []OrderLine{{"B-2", 0}, {"Q", 1}})
	hiddenErr(t, err, InvalidQuantity{0})
	got, err := Ship(&inventory, "A-1", 100)
	hiddenQty(t, got, err, 0)
}
