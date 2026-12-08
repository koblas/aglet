# Library loans

Track the loans of a small lending library. Days are whole numbers (day 1, day 2, …); fines are
in cents.

A library has books, each with an ISBN (its key), a title and a number of copies, and members,
each with an id (its key), a name and the most loans they may hold at once. A loan records the
ISBN, the member's id and the day it is due.

- `new_library(books, members)` builds a library with no loans. ISBNs are distinct, and so are
  member ids.
- `lend(library, isbn, member, day)` lends a copy of the book to the member on `day`, due 14
  days later (`day + 14`), and returns the new loan. It checks, in this order:
  1. the member exists, else `UnknownMember(id)`;
  2. the book exists, else `UnknownBook(isbn)`;
  3. the member does not already have this book on loan, else `AlreadyBorrowed`;
  4. the member holds fewer loans than their limit, else `LoanLimit(limit)`;
  5. fewer copies of the book are on loan than it has copies, else `NoCopiesLeft(isbn)`.
- `give_back(library, isbn, member, day)` ends the member's loan of that book on `day` and
  returns the fine: 25 cents for each day after the due day, at most 500. Returned on or before
  the due day, the fine is 0. It checks the member exists (`UnknownMember(id)`), then the book
  (`UnknownBook(isbn)`), then that the member has it on loan (`NotOnLoan`).
- `overdue(library, day)` lists the loans whose due day is before `day`, ordered by due day,
  then ISBN, then member id (both in byte order).

`lend` and `give_back` change the library they are given; when they fail, they leave it
unchanged.

Example: lent on day 1, a book is due on day 15. Given back on day 15 the fine is 0; on day 18,
75; on day 60, 500. On day 16, `overdue` lists it; on day 15 it does not.

## AGL

```agl
type Book = { isbn: String, title: String, copies: Int }

type Member = { id: String, name: String, max_loans: Int }

type Loan = { isbn: String, member: String, due: Int }

type Library = { books: Map<String, Book>, members: Map<String, Member>, loans: List<Loan> }

type LoanError =
  | UnknownMember(id: String)
  | UnknownBook(isbn: String)
  | AlreadyBorrowed
  | LoanLimit(limit: Int)
  | NoCopiesLeft(isbn: String)
  | NotOnLoan

fn new_library(books: List<Book>, members: List<Member>) -> Library

fn lend(library: mut Library, isbn: String; member: String, day: Int) -> Result<Loan, LoanError>

fn give_back(library: mut Library, isbn: String; member: String, day: Int) -> Result<Int, LoanError>

fn overdue(library: Library; day: Int) -> List<Loan>
```

## Go

```go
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

// LoanError is one of the variants below, always as a value, never a pointer.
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

func (UnknownMember) isLoanError()
func (UnknownBook) isLoanError()
func (AlreadyBorrowed) isLoanError()
func (LoanLimit) isLoanError()
func (NoCopiesLeft) isLoanError()
func (NotOnLoan) isLoanError()
func (e UnknownMember) Error() string
func (e UnknownBook) Error() string
func (e AlreadyBorrowed) Error() string
func (e LoanLimit) Error() string
func (e NoCopiesLeft) Error() string
func (e NotOnLoan) Error() string

func NewLibrary(books []Book, members []Member) Library

func Lend(library *Library, isbn, member string, day int) (Loan, error)

func GiveBack(library *Library, isbn, member string, day int) (int, error)

func Overdue(library Library, day int) []Loan
```
