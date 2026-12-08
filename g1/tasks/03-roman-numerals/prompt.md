# Roman numerals

Write `to_roman` and `from_roman`, which convert between integers and Roman numerals.

- The symbols are `I` 1, `V` 5, `X` 10, `L` 50, `C` 100, `D` 500, `M` 1000, upper case only.
- `to_roman` writes the canonical numeral for 1 to 3999: thousands, then hundreds, then tens, then
  units, each digit written as below (shown for units; hundreds use `C D M` and tens `X L C` in
  place of `I V X`; thousands are `M` repeated 1 to 3 times):

  | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 |
  | --- | --- | --- | --- | --- | --- | --- | --- | --- |
  | `I` | `II` | `III` | `IV` | `V` | `VI` | `VII` | `VIII` | `IX` |

  A zero digit writes nothing. Any number outside 1 to 3999 has no numeral: the result is absent.
- `from_roman` reads a numeral back. It accepts exactly the 3999 canonical numerals `to_roman`
  writes and gives their value; any other text (empty, lower case, other characters, or a
  non-canonical form such as `IIII`, `VV`, `IC` or `MMMM`) gives absence.

Examples:

- `to_roman(1994)` gives `"MCMXCIV"`; `to_roman(0)` is absent.
- `from_roman("XLII")` gives `42`; `from_roman("IIX")` is absent.

## AGL

```agl
fn to_roman(n: Int) -> Option<String>

fn from_roman(text: String) -> Option<Int>
```

## Go

```go
// ToRoman returns ok false when n is outside 1 to 3999.
func ToRoman(n int) (numeral string, ok bool)

// FromRoman returns ok false when text is not a canonical numeral.
func FromRoman(text string) (value int, ok bool)
```
