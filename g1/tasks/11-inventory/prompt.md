# Inventory

Keep the stock of a small warehouse. Each item has a SKU (its key), a name, a quantity on hand,
a reorder point and a restock level. The operations change the inventory they are given; when
one fails it returns an error and leaves the inventory exactly as it was.

- `new_inventory()` gives an empty inventory.
- `add_item(inventory, item)` adds a new item. Errors, checked in this order: an item with the
  same SKU is already there (`DuplicateSku(sku)`); the item's quantity is negative
  (`InvalidQuantity(quantity)`).
- `receive(inventory, sku, quantity)` adds `quantity` to the item's stock and returns the new
  quantity on hand.
- `ship(inventory, sku, quantity)` removes `quantity` from the item's stock and returns the new
  quantity on hand.
- `ship_order(inventory, lines)` ships every line of an order, each a SKU and a quantity, in
  order. It is all or nothing: if any line fails, the error is that of the first line that
  fails, judged against the stock left by the lines before it, and no line is shipped. The same
  SKU may appear on several lines.
- `reorder_report(inventory)` lists every item whose quantity is at or below its reorder point,
  with the amount to order to bring it up to its restock level (`restock_to - quantity`), in
  ascending SKU order (byte order).

`receive`, `ship` and each line of `ship_order` check, in this order: the SKU is known
(`UnknownSku(sku)`); the quantity is at least 1 (`InvalidQuantity(quantity)`); and, when
shipping, enough is on hand (`InsufficientStock(sku, available)`, with `available` the quantity
on hand at that point).

Example: with `"B-2"` holding 5, reorder point 5 and restock level 20, `ship(inv, "B-2", 6)`
fails with `InsufficientStock("B-2", 5)`, and `reorder_report(inv)` includes `("B-2", 15)`.

## AGL

```agl
type Item = { sku: String, name: String, quantity: Int, reorder_at: Int, restock_to: Int }

type Inventory = { items: Map<String, Item> }

type StockError =
  | DuplicateSku(sku: String)
  | UnknownSku(sku: String)
  | InvalidQuantity(quantity: Int)
  | InsufficientStock(sku: String, available: Int)

fn new_inventory() -> Inventory

fn add_item(inventory: mut Inventory, item: Item) -> Result<(), StockError>

fn receive(inventory: mut Inventory, sku: String; quantity: Int) -> Result<Int, StockError>

fn ship(inventory: mut Inventory, sku: String; quantity: Int) -> Result<Int, StockError>

fn ship_order(inventory: mut Inventory, lines: List<(String, Int)>) -> Result<(), StockError>

fn reorder_report(inventory: Inventory) -> List<(String, Int)>
```

## Go

```go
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

// StockError is one of the four variants below, always as a value, never a pointer.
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

func (DuplicateSku) isStockError()
func (UnknownSku) isStockError()
func (InvalidQuantity) isStockError()
func (InsufficientStock) isStockError()
func (e DuplicateSku) Error() string
func (e UnknownSku) Error() string
func (e InvalidQuantity) Error() string
func (e InsufficientStock) Error() string

type OrderLine struct {
	Sku      string
	Quantity int
}

type ReorderLine struct {
	Sku   string
	Order int
}

func NewInventory() Inventory

func AddItem(inventory *Inventory, item Item) error

func Receive(inventory *Inventory, sku string, quantity int) (int, error)

func Ship(inventory *Inventory, sku string, quantity int) (int, error)

func ShipOrder(inventory *Inventory, lines []OrderLine) error

func ReorderReport(inventory Inventory) []ReorderLine
```
