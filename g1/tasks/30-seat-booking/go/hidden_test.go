package g1task

import (
	"reflect"
	"testing"
)

// 3 rows of 8: ann holds row 1 seats 3-5, bob row 1 seats 7-8, cy row 2 seats 1-8.
func hiddenHall(t *testing.T) Hall {
	t.Helper()
	hall := NewHall(3, 8)
	hiddenBook(t, &hall, "ann", 1, 3, 5, 3, nil)
	hiddenBook(t, &hall, "bob", 1, 7, 8, 2, nil)
	hiddenBook(t, &hall, "cy", 2, 1, 8, 8, nil)
	return hall
}

func hiddenFree(t *testing.T, hall Hall, row, first, last int, want bool) {
	t.Helper()
	if got := IsFree(hall, row, first, last); got != want {
		t.Errorf("IsFree(hall, %d, %d, %d) = %v, want %v", row, first, last, got, want)
	}
}

func hiddenBook(t *testing.T, hall *Hall, name string, row, first, last int, want int, wantErr error) {
	t.Helper()
	got, err := Book(hall, name, row, first, last)
	if !reflect.DeepEqual(err, wantErr) || (wantErr == nil && got != want) {
		t.Errorf("Book(hall, %q, %d, %d, %d) = %d, %#v; want %d, %#v", name, row, first, last, got, err, want, wantErr)
	}
}

func hiddenCancel(t *testing.T, hall *Hall, name string, want int) {
	t.Helper()
	if got := Cancel(hall, name); got != want {
		t.Errorf("Cancel(hall, %q) = %d, want %d", name, got, want)
	}
}

func hiddenBlock(t *testing.T, hall Hall, row, size int, want int, wantOk bool) {
	t.Helper()
	got, ok := FindBlock(hall, row, size)
	if ok != wantOk || (wantOk && got != want) {
		t.Errorf("FindBlock(hall, %d, %d) = %d, %v; want %d, %v", row, size, got, ok, want, wantOk)
	}
}

func hiddenAnywhere(t *testing.T, hall *Hall, name string, size int, wantRow, wantFirst int, wantOk bool) {
	t.Helper()
	row, first, ok := BookAnywhere(hall, name, size)
	if ok != wantOk || (wantOk && (row != wantRow || first != wantFirst)) {
		t.Errorf("BookAnywhere(hall, %q, %d) = %d, %d, %v; want %d, %d, %v", name, size, row, first, ok, wantRow, wantFirst, wantOk)
	}
}

func TestIsFree(t *testing.T) {
	hall := hiddenHall(t)
	hiddenFree(t, hall, 1, 1, 2, true)
	hiddenFree(t, hall, 1, 6, 6, true)
	hiddenFree(t, hall, 1, 1, 3, false)
	hiddenFree(t, hall, 1, 5, 6, false)
	hiddenFree(t, hall, 1, 1, 8, false)
	hiddenFree(t, hall, 2, 4, 4, false)
	hiddenFree(t, hall, 3, 1, 8, true)
}

func TestIsFreeOutsideTheHall(t *testing.T) {
	hall := hiddenHall(t)
	hiddenFree(t, hall, 0, 1, 2, false)
	hiddenFree(t, hall, 4, 1, 2, false)
	hiddenFree(t, hall, 3, 0, 2, false)
	hiddenFree(t, hall, 3, 7, 9, false)
	hiddenFree(t, hall, 3, 5, 4, false)
}

func TestBook(t *testing.T) {
	hall := hiddenHall(t)
	hiddenBook(t, &hall, "dee", 1, 1, 2, 2, nil)
	hiddenBook(t, &hall, "dee", 1, 6, 6, 1, nil)
	hiddenBook(t, &hall, "eve", 3, 2, 7, 6, nil)
	hiddenFree(t, hall, 1, 1, 1, false)
	hiddenFree(t, hall, 3, 1, 1, true)
	hiddenFree(t, hall, 3, 8, 8, true)
}

func TestBookTaken(t *testing.T) {
	hall := hiddenHall(t)
	hiddenBook(t, &hall, "dee", 1, 1, 4, 0, SeatTaken{3, "ann"})
	hiddenBook(t, &hall, "dee", 1, 4, 8, 0, SeatTaken{4, "ann"})
	hiddenBook(t, &hall, "dee", 1, 6, 8, 0, SeatTaken{7, "bob"})
	hiddenBook(t, &hall, "ann", 2, 8, 8, 0, SeatTaken{8, "cy"})
	hiddenFree(t, hall, 1, 1, 2, true)
	hiddenFree(t, hall, 1, 6, 6, true)
}

func TestBookErrorsInOrder(t *testing.T) {
	hall := hiddenHall(t)
	hiddenBook(t, &hall, "dee", 0, 0, 9, 0, NoSuchRow{0})
	hiddenBook(t, &hall, "dee", 4, 1, 2, 0, NoSuchRow{4})
	hiddenBook(t, &hall, "dee", 1, 0, 4, 0, BadRange{0, 4})
	hiddenBook(t, &hall, "dee", 2, 5, 9, 0, BadRange{5, 9})
	hiddenBook(t, &hall, "dee", 3, 6, 5, 0, BadRange{6, 5})
	hiddenFree(t, hall, 3, 1, 8, true)
}

func TestCancel(t *testing.T) {
	hall := hiddenHall(t)
	hiddenBook(t, &hall, "ann", 3, 1, 4, 4, nil)
	hiddenCancel(t, &hall, "ann", 7)
	hiddenCancel(t, &hall, "ann", 0)
	hiddenCancel(t, &hall, "zed", 0)
	hiddenFree(t, hall, 1, 1, 6, true)
	hiddenFree(t, hall, 3, 1, 8, true)
	hiddenBook(t, &hall, "dee", 1, 5, 7, 0, SeatTaken{7, "bob"})
}

func TestFindBlock(t *testing.T) {
	hall := hiddenHall(t)
	hiddenBlock(t, hall, 1, 1, 1, true)
	hiddenBlock(t, hall, 1, 2, 1, true)
	hiddenBlock(t, hall, 1, 3, 0, false)
	hiddenBlock(t, hall, 2, 1, 0, false)
	hiddenBlock(t, hall, 3, 8, 1, true)
	hiddenBlock(t, hall, 3, 9, 0, false)
	hiddenBlock(t, hall, 3, 0, 0, false)
	hiddenBlock(t, hall, 4, 1, 0, false)
}

func TestFindBlockAfterBookings(t *testing.T) {
	hall := hiddenHall(t)
	hiddenBook(t, &hall, "dee", 1, 1, 1, 1, nil)
	hiddenBlock(t, hall, 1, 1, 2, true)
	hiddenBlock(t, hall, 1, 2, 0, false)
	hiddenCancel(t, &hall, "ann", 3)
	hiddenBlock(t, hall, 1, 5, 2, true)
	hiddenBlock(t, hall, 1, 6, 0, false)
}

func TestBookAnywhere(t *testing.T) {
	hall := hiddenHall(t)
	hiddenAnywhere(t, &hall, "dee", 2, 1, 1, true)
	hiddenAnywhere(t, &hall, "eve", 2, 3, 1, true)
	hiddenAnywhere(t, &hall, "fay", 1, 1, 6, true)
	hiddenAnywhere(t, &hall, "gus", 6, 3, 3, true)
	hiddenAnywhere(t, &hall, "hal", 1, 0, 0, false)
	hiddenAnywhere(t, &hall, "hal", 0, 0, 0, false)
	hiddenCancel(t, &hall, "eve", 2)
	hiddenBook(t, &hall, "hal", 3, 2, 3, 0, SeatTaken{3, "gus"})
	hiddenAnywhere(t, &hall, "hal", 2, 3, 1, true)
}
