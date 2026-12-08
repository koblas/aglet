package g1task

import (
	"reflect"
	"testing"
)

func hiddenLibrary() Library {
	books := []Book{{"111", "Dune", 2}, {"222", "Emma", 1}, {"333", "Ulysses", 1}}
	members := []Member{{"m1", "Ana", 2}, {"m2", "Ben", 1}, {"m3", "Cy", 0}, {"m4", "Di", 3}}
	return NewLibrary(books, members)
}

func hiddenLent(t *testing.T, lib *Library, isbn, member string, day int, want Loan) {
	t.Helper()
	got, err := Lend(lib, isbn, member, day)
	if err != nil || got != want {
		t.Errorf("Lend(%q, %q, %d) = %#v, %v; want %#v", isbn, member, day, got, err, want)
	}
}

func hiddenLendFails(t *testing.T, lib *Library, isbn, member string, day int, want error) {
	t.Helper()
	_, err := Lend(lib, isbn, member, day)
	if !reflect.DeepEqual(err, want) {
		t.Errorf("Lend(%q, %q, %d) error = %#v, want %#v", isbn, member, day, err, want)
	}
}

func hiddenFine(t *testing.T, lib *Library, isbn, member string, day int, want int) {
	t.Helper()
	got, err := GiveBack(lib, isbn, member, day)
	if err != nil || got != want {
		t.Errorf("GiveBack(%q, %q, %d) = %v, %v; want %v", isbn, member, day, got, err, want)
	}
}

func hiddenBackFails(t *testing.T, lib *Library, isbn, member string, day int, want error) {
	t.Helper()
	_, err := GiveBack(lib, isbn, member, day)
	if !reflect.DeepEqual(err, want) {
		t.Errorf("GiveBack(%q, %q, %d) error = %#v, want %#v", isbn, member, day, err, want)
	}
}

func hiddenOverdue(t *testing.T, lib *Library, day int, want []Loan) {
	t.Helper()
	got := Overdue(*lib, day)
	if len(got) == 0 && len(want) == 0 {
		return
	}
	if !reflect.DeepEqual(got, want) {
		t.Errorf("Overdue(%d) = %#v, want %#v", day, got, want)
	}
}

func TestLendSetsDueDay(t *testing.T) {
	lib := hiddenLibrary()
	hiddenLent(t, &lib, "111", "m1", 1, Loan{"111", "m1", 15})
	hiddenLent(t, &lib, "333", "m1", 7, Loan{"333", "m1", 21})
}

func TestLendUnknownMemberOrBook(t *testing.T) {
	lib := hiddenLibrary()
	hiddenLendFails(t, &lib, "111", "zz", 1, UnknownMember{"zz"})
	hiddenLendFails(t, &lib, "999", "zz", 1, UnknownMember{"zz"})
	hiddenLendFails(t, &lib, "999", "m1", 1, UnknownBook{"999"})
}

func TestAlreadyBorrowed(t *testing.T) {
	lib := hiddenLibrary()
	hiddenLent(t, &lib, "111", "m1", 1, Loan{"111", "m1", 15})
	hiddenLendFails(t, &lib, "111", "m1", 2, AlreadyBorrowed{})
}

func TestLoanLimit(t *testing.T) {
	lib := hiddenLibrary()
	hiddenLent(t, &lib, "111", "m2", 1, Loan{"111", "m2", 15})
	hiddenLendFails(t, &lib, "222", "m2", 1, LoanLimit{1})
	hiddenLendFails(t, &lib, "111", "m2", 1, AlreadyBorrowed{})
	hiddenLendFails(t, &lib, "111", "m3", 1, LoanLimit{0})
}

func TestNoCopiesLeft(t *testing.T) {
	lib := hiddenLibrary()
	hiddenLent(t, &lib, "222", "m1", 1, Loan{"222", "m1", 15})
	hiddenLendFails(t, &lib, "222", "m2", 2, NoCopiesLeft{"222"})
	hiddenLendFails(t, &lib, "222", "m3", 2, LoanLimit{0})
	hiddenLent(t, &lib, "111", "m2", 2, Loan{"111", "m2", 16})
	hiddenLent(t, &lib, "111", "m1", 3, Loan{"111", "m1", 17})
}

func TestGiveBackFines(t *testing.T) {
	lib := hiddenLibrary()
	hiddenLent(t, &lib, "111", "m1", 1, Loan{"111", "m1", 15})
	hiddenFine(t, &lib, "111", "m1", 15, 0)
	hiddenLent(t, &lib, "111", "m1", 1, Loan{"111", "m1", 15})
	hiddenFine(t, &lib, "111", "m1", 18, 75)
	hiddenLent(t, &lib, "111", "m1", 1, Loan{"111", "m1", 15})
	hiddenFine(t, &lib, "111", "m1", 34, 475)
	hiddenLent(t, &lib, "111", "m1", 1, Loan{"111", "m1", 15})
	hiddenFine(t, &lib, "111", "m1", 60, 500)
	hiddenLent(t, &lib, "111", "m1", 10, Loan{"111", "m1", 24})
	hiddenFine(t, &lib, "111", "m1", 5, 0)
}

func TestGiveBackErrors(t *testing.T) {
	lib := hiddenLibrary()
	hiddenBackFails(t, &lib, "111", "zz", 1, UnknownMember{"zz"})
	hiddenBackFails(t, &lib, "999", "m1", 1, UnknownBook{"999"})
	hiddenBackFails(t, &lib, "111", "m1", 1, NotOnLoan{})
	hiddenLent(t, &lib, "111", "m2", 1, Loan{"111", "m2", 15})
	hiddenBackFails(t, &lib, "111", "m1", 2, NotOnLoan{})
	hiddenFine(t, &lib, "111", "m2", 2, 0)
	hiddenBackFails(t, &lib, "111", "m2", 3, NotOnLoan{})
}

func TestGiveBackFreesACopy(t *testing.T) {
	lib := hiddenLibrary()
	hiddenLent(t, &lib, "222", "m1", 1, Loan{"222", "m1", 15})
	hiddenLendFails(t, &lib, "222", "m2", 2, NoCopiesLeft{"222"})
	hiddenFine(t, &lib, "222", "m1", 3, 0)
	hiddenLent(t, &lib, "222", "m2", 3, Loan{"222", "m2", 17})
}

func TestFailedCallsChangeNothing(t *testing.T) {
	lib := hiddenLibrary()
	hiddenLendFails(t, &lib, "222", "m3", 1, LoanLimit{0})
	hiddenLendFails(t, &lib, "999", "m1", 1, UnknownBook{"999"})
	hiddenBackFails(t, &lib, "111", "m1", 1, NotOnLoan{})
	hiddenOverdue(t, &lib, 100, nil)
}

func TestOverdueOrder(t *testing.T) {
	lib := hiddenLibrary()
	hiddenLent(t, &lib, "111", "m2", 1, Loan{"111", "m2", 15})
	hiddenLent(t, &lib, "222", "m1", 1, Loan{"222", "m1", 15})
	hiddenLent(t, &lib, "111", "m1", 1, Loan{"111", "m1", 15})
	hiddenLendFails(t, &lib, "333", "m2", 9, LoanLimit{1})
	hiddenLent(t, &lib, "333", "m4", 9, Loan{"333", "m4", 23})
	hiddenOverdue(t, &lib, 15, nil)
	hiddenOverdue(t, &lib, 16, []Loan{Loan{"111", "m1", 15}, Loan{"111", "m2", 15}, Loan{"222", "m1", 15}})
	hiddenFine(t, &lib, "111", "m1", 20, 125)
	hiddenOverdue(t, &lib, 30, []Loan{Loan{"111", "m2", 15}, Loan{"222", "m1", 15}, Loan{"333", "m4", 23}})
}
