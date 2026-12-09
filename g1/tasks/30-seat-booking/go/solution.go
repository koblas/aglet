package g1task

import "fmt"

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

func (NoSuchRow) isBookingError() {}
func (BadRange) isBookingError()  {}
func (SeatTaken) isBookingError() {}

func (e NoSuchRow) Error() string { return fmt.Sprintf("no row %d", e.Row) }
func (e BadRange) Error() string  { return fmt.Sprintf("bad range %d-%d", e.First, e.Last) }
func (e SeatTaken) Error() string { return fmt.Sprintf("seat %d is taken by %s", e.Seat, e.Holder) }

func NewHall(rows int, seatsPerRow int) Hall {
	return Hall{Rows: rows, SeatsPerRow: seatsPerRow}
}

func firstTaken(hall Hall, row int, first int, last int) (int, string, bool) {
	seat, holder, found := 0, "", false
	for _, b := range hall.Bookings {
		if b.Row == row && b.First <= last && b.Last >= first {
			if s := max(b.First, first); !found || s < seat {
				seat, holder, found = s, b.Name, true
			}
		}
	}
	return seat, holder, found
}

func valid(hall Hall, row int, first int, last int) error {
	if row < 1 || row > hall.Rows {
		return NoSuchRow{row}
	}
	if first < 1 || last > hall.SeatsPerRow || first > last {
		return BadRange{first, last}
	}
	return nil
}

func IsFree(hall Hall, row int, first int, last int) bool {
	if valid(hall, row, first, last) != nil {
		return false
	}
	_, _, taken := firstTaken(hall, row, first, last)
	return !taken
}

func Book(hall *Hall, name string, row int, first int, last int) (int, error) {
	if err := valid(*hall, row, first, last); err != nil {
		return 0, err
	}
	if seat, holder, taken := firstTaken(*hall, row, first, last); taken {
		return 0, SeatTaken{seat, holder}
	}
	hall.Bookings = append(hall.Bookings, Booking{name, row, first, last})
	return last - first + 1, nil
}

func Cancel(hall *Hall, name string) int {
	seats := 0
	var kept []Booking
	for _, b := range hall.Bookings {
		if b.Name == name {
			seats += b.Last - b.First + 1
		} else {
			kept = append(kept, b)
		}
	}
	hall.Bookings = kept
	return seats
}

func FindBlock(hall Hall, row int, size int) (int, bool) {
	if size < 1 {
		return 0, false
	}
	for first := 1; first+size-1 <= hall.SeatsPerRow; first++ {
		if IsFree(hall, row, first, first+size-1) {
			return first, true
		}
	}
	return 0, false
}

func BookAnywhere(hall *Hall, name string, size int) (int, int, bool) {
	for row := 1; row <= hall.Rows; row++ {
		if first, ok := FindBlock(*hall, row, size); ok {
			if _, err := Book(hall, name, row, first, first+size-1); err == nil {
				return row, first, true
			}
		}
	}
	return 0, 0, false
}
