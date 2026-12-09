# Seat booking

Book seats in a hall. The hall has `rows` rows, numbered from 1, each with `seats_per_row` seats,
numbered from 1. A booking gives one name a run of neighbouring seats in one row, from seat
`first` to seat `last`, both included. A name may hold several bookings. The operations that
change the hall change the one they are given; one that fails leaves it exactly as it was.

A row and a range are valid when the row is one of the hall's and `1 <= first <= last <=
seats_per_row`.

- `new_hall(rows, seats_per_row)` gives a hall with no bookings.
- `is_free(hall, row, first, last)` is true when the row and range are valid and none of the
  seats `first` to `last` of the row is booked.
- `book(hall, name, row, first, last)` books the seats for `name` and returns how many seats that
  is. Errors, checked in this order: the row is not one of the hall's (`NoSuchRow(row)`); the
  range is not valid (`BadRange(first, last)`); a seat of the range is booked
  (`SeatTaken(seat, holder)`, with `seat` the lowest booked seat of the range and `holder` the
  name that holds it).
- `cancel(hall, name)` removes every booking held by `name` and returns how many seats that
  frees, 0 when the name holds none.
- `find_block(hall, row, size)` is the lowest `first` for which the `size` seats starting at
  `first` are free in `row`, if there is one. There is none when `size` is less than 1 or the row
  is not one of the hall's.
- `book_anywhere(hall, name, size)` books `size` neighbouring seats for `name` in the lowest row
  that has such a block, at the lowest seats there, and returns the row and the first seat. When
  no row has one, or `size` is less than 1, it books nothing and returns nothing.

Example: in a hall of 3 rows of 8 where `"ann"` holds seats 3 to 5 of row 1,
`book(hall, "dee", 1, 1, 4)` fails with `SeatTaken(3, "ann")`, `find_block(hall, 1, 3)` is 6 and
`book_anywhere(hall, "dee", 4)` books seats 1 to 4 of row 2 and returns `(2, 1)`.

## AGL

```agl
type Booking = { name: String, row: Int, first: Int, last: Int }

type Hall = { rows: Int, seats_per_row: Int, bookings: List<Booking> }

type BookingError =
  | NoSuchRow(row: Int)
  | BadRange(first: Int, last: Int)
  | SeatTaken(seat: Int, holder: String)

fn new_hall(rows: Int; seats_per_row: Int) -> Hall

fn is_free(hall: Hall, row: Int; first: Int, last: Int) -> Bool

fn book(hall: mut Hall, name: String, row: Int; first: Int, last: Int) -> Result<Int, BookingError>

fn cancel(hall: mut Hall, name: String) -> Int

fn find_block(hall: Hall, row: Int; size: Int) -> Option<Int>

fn book_anywhere(hall: mut Hall, name: String; size: Int) -> Option<(Int, Int)>
```

## Go

`FindBlock` and `BookAnywhere` return false as their last result when there is nothing to return;
`BookAnywhere` returns the row, then the first seat.

```go
type Booking struct {
	Name  string
	Row   int
	First int
	Last  int
}

type Hall struct {
	Rows        int
	SeatsPerRow int
	Bookings    []Booking
}

// BookingError is one of the three variants below, always as a value, never a pointer.
type BookingError interface {
	error
	isBookingError()
}

type NoSuchRow struct{ Row int }

type BadRange struct {
	First int
	Last  int
}

type SeatTaken struct {
	Seat   int
	Holder string
}

func (NoSuchRow) isBookingError()
func (BadRange) isBookingError()
func (SeatTaken) isBookingError()
func (e NoSuchRow) Error() string
func (e BadRange) Error() string
func (e SeatTaken) Error() string

func NewHall(rows int, seatsPerRow int) Hall

func IsFree(hall Hall, row int, first int, last int) bool

func Book(hall *Hall, name string, row int, first int, last int) (int, error)

func Cancel(hall *Hall, name string) int

func FindBlock(hall Hall, row int, size int) (int, bool)

func BookAnywhere(hall *Hall, name string, size int) (row int, first int, ok bool)
```
