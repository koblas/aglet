# Unit quantities

Parse, convert, add and print lengths. A length is a whole, non-negative amount of one of four
units:

| Unit | Written | Millimetres |
| --- | --- | --- |
| `Millimetre` | `mm` | 1 |
| `Centimetre` | `cm` | 10 |
| `Metre` | `m` | 1000 |
| `Kilometre` | `km` | 1000000 |

`parse_length(text)` reads a length such as `"12km"`, `"300 m"` or `" 5cm "`:

1. Surrounding spaces are removed. If nothing is left, the error is `Empty`.
2. The number is the run of ASCII digits (`0`–`9`) at the start. If there is none, the error is
   `MissingNumber(text)`, `text` being the input with its surrounding spaces removed. Numbers
   have at most 9 digits; leading zeros are allowed (`"007mm"` is 7 mm).
3. Spaces after the number are skipped. If nothing is left, the error is `MissingUnit`.
4. What is left must be exactly one of `mm`, `cm`, `m`, `km` (lower case); otherwise the error
   is `UnknownUnit(rest)`, `rest` being what is left.

So `"-5m"` fails with `MissingNumber("-5m")`, `"1.5km"` with `UnknownUnit(".5km")` and
`"12 k m"` with `UnknownUnit("k m")`.

`to_millimetres(length)` gives the length in millimetres.

`convert(length, to)` expresses `length` in the unit `to`. When it is not a whole number of
that unit, it fails with `Inexact(remainder)`, `remainder` being the millimetres left over:
1234 mm to metres fails with `Inexact(234)`.

`add(a, plus)` adds two lengths. The result is in the smaller of their two units: 1 km plus
250 m is 1250 m.

`format_length(length)` writes the amount, one space and the unit as written above: `"12 km"`.

## AGL

```agl
type Unit =
  | Millimetre
  | Centimetre
  | Metre
  | Kilometre

type Length = { amount: Int, unit: Unit }

type ParseError =
  | Empty
  | MissingNumber(text: String)
  | MissingUnit
  | UnknownUnit(text: String)

type Inexact = { remainder: Int }

fn parse_length(text: String) -> Result<Length, ParseError>

fn to_millimetres(length: Length) -> Int

fn convert(length: Length; to: Unit) -> Result<Length, Inexact>

fn add(a: Length; plus: Length) -> Length

fn format_length(length: Length) -> String
```

## Go

```go
// Unit is Millimetre, Centimetre, Metre or Kilometre, as a value.
type Unit interface{ isUnit() }

type Millimetre struct{}

type Centimetre struct{}

type Metre struct{}

type Kilometre struct{}

func (Millimetre) isUnit()
func (Centimetre) isUnit()
func (Metre) isUnit()
func (Kilometre) isUnit()

type Length struct {
	Amount int
	Unit   Unit
}

// ParseError is one of the variants below, always as a value, never a pointer.
type ParseError interface {
	error
	isParseError()
}

type Empty struct{}

type MissingNumber struct{ Text string }

type MissingUnit struct{}

type UnknownUnit struct{ Text string }

func (Empty) isParseError()
func (MissingNumber) isParseError()
func (MissingUnit) isParseError()
func (UnknownUnit) isParseError()
func (e Empty) Error() string
func (e MissingNumber) Error() string
func (e MissingUnit) Error() string
func (e UnknownUnit) Error() string

// Inexact is the error of Convert, as a value.
type Inexact struct{ Remainder int }

func (e Inexact) Error() string

func ParseLength(text string) (Length, error)

func ToMillimetres(length Length) int

func Convert(length Length, to Unit) (Length, error)

func Add(a, plus Length) Length

func FormatLength(length Length) string
```
