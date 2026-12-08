package g1task

import (
	"fmt"
	"sort"
)

type Book struct {
	Isbn   string
	Title  string
	Copies int
}

type Member struct {
	ID       string
	Name     string
	MaxLoans int
}

type Loan struct {
	Isbn   string
	Member string
	Due    int
}

type Library struct {
	Books   map[string]Book
	Members map[string]Member
	Loans   []Loan
}

type LoanError interface {
	error
	isLoanError()
}

type UnknownMember struct{ ID string }

type UnknownBook struct{ Isbn string }

type AlreadyBorrowed struct{}

type LoanLimit struct{ Limit int }

type NoCopiesLeft struct{ Isbn string }

type NotOnLoan struct{}

func (UnknownMember) isLoanError()   {}
func (UnknownBook) isLoanError()     {}
func (AlreadyBorrowed) isLoanError() {}
func (LoanLimit) isLoanError()       {}
func (NoCopiesLeft) isLoanError()    {}
func (NotOnLoan) isLoanError()       {}

func (e UnknownMember) Error() string   { return "unknown member " + e.ID }
func (e UnknownBook) Error() string     { return "unknown book " + e.Isbn }
func (e AlreadyBorrowed) Error() string { return "already borrowed" }
func (e LoanLimit) Error() string       { return fmt.Sprintf("limit of %d loans", e.Limit) }
func (e NoCopiesLeft) Error() string    { return "no copies left of " + e.Isbn }
func (e NotOnLoan) Error() string       { return "not on loan" }

func NewLibrary(books []Book, members []Member) Library {
	lib := Library{Books: map[string]Book{}, Members: map[string]Member{}}
	for _, b := range books {
		lib.Books[b.Isbn] = b
	}
	for _, m := range members {
		lib.Members[m.ID] = m
	}
	return lib
}

func known(lib *Library, isbn, member string) (Member, Book, error) {
	who, ok := lib.Members[member]
	if !ok {
		return Member{}, Book{}, UnknownMember{member}
	}
	book, ok := lib.Books[isbn]
	if !ok {
		return Member{}, Book{}, UnknownBook{isbn}
	}
	return who, book, nil
}

func Lend(library *Library, isbn, member string, day int) (Loan, error) {
	who, book, err := known(library, isbn, member)
	if err != nil {
		return Loan{}, err
	}
	held, out := 0, 0
	for _, l := range library.Loans {
		if l.Member == member {
			if l.Isbn == isbn {
				return Loan{}, AlreadyBorrowed{}
			}
			held++
		}
		if l.Isbn == isbn {
			out++
		}
	}
	if held >= who.MaxLoans {
		return Loan{}, LoanLimit{who.MaxLoans}
	}
	if out >= book.Copies {
		return Loan{}, NoCopiesLeft{isbn}
	}
	loan := Loan{isbn, member, day + 14}
	library.Loans = append(library.Loans, loan)
	return loan, nil
}

func GiveBack(library *Library, isbn, member string, day int) (int, error) {
	if _, _, err := known(library, isbn, member); err != nil {
		return 0, err
	}
	for i, l := range library.Loans {
		if l.Isbn == isbn && l.Member == member {
			library.Loans = append(library.Loans[:i:i], library.Loans[i+1:]...)
			return min(max(day-l.Due, 0)*25, 500), nil
		}
	}
	return 0, NotOnLoan{}
}

func Overdue(library Library, day int) []Loan {
	var out []Loan
	for _, l := range library.Loans {
		if l.Due < day {
			out = append(out, l)
		}
	}
	sort.Slice(out, func(i, j int) bool {
		a, b := out[i], out[j]
		if a.Due != b.Due {
			return a.Due < b.Due
		}
		if a.Isbn != b.Isbn {
			return a.Isbn < b.Isbn
		}
		return a.Member < b.Member
	})
	return out
}
