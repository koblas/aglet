# CSV records

Write `parse_people`, which turns the lines of a small CSV file into person records, or reports
the first line that is wrong and why.

Each line holds three fields separated by commas: `name,age,email`. There is no quoting: every
comma separates fields.

- Lines are numbered from 1, counting every line, blank ones included.
- A line that is empty or holds only spaces is skipped.
- Each field has its surrounding spaces removed before it is checked or stored.
- **Header.** If the first line that is not skipped has exactly the three fields `name`, `age`
  and `email` (lower case, in that order, after the spaces are removed), it is a header and is
  skipped. Only that line can be a header; a later line like it is an ordinary row.
- A row is checked in this order, and the first problem found is reported:
  1. It has exactly 3 fields, else `WrongFieldCount(found)`, `found` the number of fields.
  2. The name is not empty, else `EmptyName`.
  3. The age is 1 to 3 ASCII digits (`0`–`9`, nothing else, no sign) with a value from 0 to 150,
     else `BadAge(text)`, `text` the age field.
  4. The email has exactly one `@`, at least one character before it, and after it a part that
     contains a `.` that is neither its first nor its last character; else `BadEmail(text)`,
     `text` the email field.
- The first wrong row, in line order, is the error, with its line number. Otherwise the result
  is the people of every row, in line order. No rows gives an empty list.

Example: `["name, age, email", "", "Ann, 34, ann@example.com", "Bo,x,bo@example.com"]` fails
with line 4, `BadAge("x")`; without its last line it gives one person, Ann, 34,
`ann@example.com`.

## AGL

```agl
type Person = { name: String, age: Int, email: String }

type Problem =
  | WrongFieldCount(found: Int)
  | EmptyName
  | BadAge(text: String)
  | BadEmail(text: String)

type CsvError = { line: Int, problem: Problem }

fn parse_people(lines: List<String>) -> Result<List<Person>, CsvError>
```

## Go

```go
type Person struct {
	Name  string
	Age   int
	Email string
}

// Problem is one of WrongFieldCount, EmptyName, BadAge or BadEmail, as a value.
type Problem interface{ isProblem() }

type WrongFieldCount struct{ Found int }

type EmptyName struct{}

type BadAge struct{ Text string }

type BadEmail struct{ Text string }

func (WrongFieldCount) isProblem()
func (EmptyName) isProblem()
func (BadAge) isProblem()
func (BadEmail) isProblem()

// CsvError is the error ParsePeople returns, as a value, never a pointer.
type CsvError struct {
	Line    int
	Problem Problem
}

func (e CsvError) Error() string

func ParsePeople(lines []string) ([]Person, error)
```
