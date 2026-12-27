# Numbers

`Int` is a 64-bit signed integer and `Float` is a 64-bit float. An integer
operation whose result does not fit its type traps. Nothing converts from one
numeric type to another unless the program writes the conversion.

## The problem

Three habits from other languages produce a wrong number without an error.

- **Overflow wraps.** In Go and Java, adding 1 to a variable that holds the
  largest 64-bit integer gives the smallest one, a negative number, and the
  program goes on. C# does the same outside a `checked` context. Rust panics on overflow in a debug build and wraps in a
  release build, so the two builds disagree.
- **Types widen on their own.** In C and Java, `total / count` with an `int`
  and a `double` converts the `int` without a word in the source. In
  JavaScript every number is a float, and an integer above 2^53 loses its low
  digits.
- **One notation for safe and unsafe conversions.** Go's `int32(n)` and
  Rust's `n as i32` read the same whether the value is kept or its high bits
  are dropped.

AGL traps on overflow in every build, gives each operator two operands of one
type, and spells a conversion that can lose information differently from one
that cannot.

## The form

```rust title="AGL"
module app

import std.string

pub fn mean(total: Int; count: Positive) -> Float {
  total.to_float() / count.to_float()
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let level: Int32 = 3
  let wide = Int(level) + 1_000
  let ratio = mean(7, count: 2)
  io.console.print(f"{wide} {ratio} {7 / 2} {7 % 2}")?
  io.console.print(string.debug(ratio.round()))?
  io.console.print(string.debug(UInt8.of(300)))?
  return Ok(())
}
```

```text title="agl run"
1003 3.5 3 1
Some(4)
None
```

`Int(level)` widens an `Int32`, which cannot fail. `to_float()` turns each
`Int` into a `Float` before the division. `7 / 2` is integer division and
gives 3. `round()` returns an `Option<Int>`, because a `Float` may be NaN or
an infinity. `UInt8.of(300)` is `None`: 300 does not fit.

## The types

| Type | Size | Range |
| --- | --- | --- |
| `Int8`, `Int16`, `Int32`, `Int` | 8, 16, 32 and 64 bits, signed | -2^(n-1) to 2^(n-1) - 1 |
| `UInt8`, `UInt16`, `UInt32`, `UInt64` | 8, 16, 32 and 64 bits, unsigned | 0 to 2^n - 1 |
| `Float32`, `Float` | 32 and 64 bits | IEEE 754 binary32 and binary64 |

`Int` and `Float` are the defaults. There is no `Int64` and no `Float64`: one
type has one name. A sized type is for a layout, a wire format or a foreign
signature that fixes the width.

`Natural` (0 and up), `Positive` (1 and up) and `Byte` (0 to 255) are
refinements of `Int`, not separate machine types.
[Contracts and refinements](contracts.md) covers refinements.

### Literals

| Literal | Examples | Rule |
| --- | --- | --- |
| Integer | `0`, `42`, `1_000`, `0xFF`, `0b1010` | No leading zeros and no octal. The type comes from the context, and is `Int` without one |
| Float | `3.14`, `1.0e9` | Digits on both sides of the dot. `Float32` from the context, otherwise `Float` |

A literal takes its type from the binding or the parameter it meets:
`let level: Int32 = 3`. An integer literal never becomes a float: a `Float`
is written `3.0`. A literal has no suffix, so `800ms` is
`lex-number-suffix-invalid`, and a duration is `time.ms(800)` from
`std.time`.

## Overflow

`+`, `-`, `*`, negation, `abs` and `pow` trap with `Overflow` when the result
does not fit the type. So does subtracting below zero in an unsigned type.

```rust title="AGL"
module app

pub fn next(n: Int) -> Int {
  n + 1
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"{next(Int.max_value)}")?
  return Ok(())
}
```

```text title="agl run"
src/main.agl:4:3: trap Overflow: the result does not fit `Int`
  src/main.agl:4:3
  src/main.agl:8:23
  src/main.agl:7:1
```

The program stops with exit status 101. A trap is not an error value: it
marks a bug in the program, and no caller handles it.

Code that wants another behaviour says so by name.

| Method | Result when the value does not fit |
| --- | --- |
| `a + b` | Traps |
| `a.checked_add(b)`, `checked_sub`, `checked_mul` | `None` |
| `a.wrapping_add(b)`, `wrapping_sub`, `wrapping_mul` | The low bits: arithmetic modulo 2^n |

The check has a cost: one test per operation. Where the checker proves from
the types that a result fits, it leaves the test out, and
[`agl query overflow <fn>`](../toolchain/query.md#agl-query-overflow) lists the operations of a function that keep it.

Floats do not trap. They follow IEEE 754 and produce infinities and NaN.

## Conversions

```rust title="AGL"
module app

import std.string

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let small: UInt8 = 200
  let single: Float32 = 1.5
  io.console.print(f"{UInt16(small)} {Int(small)} {Float(single)}")?
  io.console.print(f"{small.to_int()} {7.to_float()} {UInt8.truncate(300)}")?
  io.console.print(string.debug(Int32.of(70_000)))?
  io.console.print(string.debug(Int8.of(70_000)))?
  io.console.print(string.debug(2.5.floor()))?
  io.console.print(string.debug(Int.parse("42")))?
  io.console.print(string.debug(Float.parse("x")))?
  return Ok(())
}
```

```text title="agl run"
200 200 1.5
200 7.0 44
Some(70000)
None
Some(2)
Some(42)
None
```

| Form | From | To | When the value does not fit |
| --- | --- | --- | --- |
| `T(value)` | A numeric type whose every value is a value of `T`, or a `Char` | `T` | Cannot happen |
| `value.to_int()` | Any integer type | `Int`; `Option<Int>` from `UInt64` | `None`, from `UInt64` only |
| `T.of(n)` | `Int` | `Option<T>` | `None` |
| `T.truncate(n)` | `Int` | `T` | Keeps the low bits |
| `value.to_float()` | An integer, or `Float32` | `Float` | The nearest `Float` |
| `f.round()`, `f.floor()`, `f.trunc()` | `Float` | `Option<Int>` | `None`, for NaN and the infinities too |
| `Float32.nearest(f)` | `Float` | `Float32` | The nearest `Float32` |
| `Int.parse(text)`, `Float.parse(text)` | `String` | `Option<Int>`, `Option<Float>` | `None` |

`T(value)` is the lossless conversion. It is legal for these pairs and no
others:

| From | To |
| --- | --- |
| A signed integer | A wider signed integer |
| An unsigned integer | A wider unsigned integer, or a signed integer that is strictly wider |
| `Float32` | `Float` |
| `Char` | `Int`, `UInt32`, `Int32` or `UInt64`: its code point |

Nothing converts to `Char` this way. `Char.of(n)` gives the character with
code point `n` as an `Option<Char>`: [Strings](strings.md#one-character-char)
covers it.

This is not a cast. A cast uses one notation for a conversion that keeps the
value and one that changes it. `T(value)` exists for the first kind only, and
the second kind has a name that says what happens to a value that does not
fit: `of` or `truncate`. The cost is length: a conversion between two sized
types that is not lossless goes through `Int`, as in
`Int8.of(level.to_int())`.

## Operators

| Operators | On | Rule |
| --- | --- | --- |
| `+`, `-`, `*` | Two operands of one numeric type | Integers trap on overflow |
| `/`, `%` | Two operands of one numeric type | Integer division truncates towards zero: `-7 / 2` is `-3`. An integer divisor that may be zero is `contract-divisor-zero` |
| `==`, `!=`, `<`, `<=`, `>`, `>=` | Two operands of one type | Do not chain: `a < b < c` is `syntax-comparison-chain-forbidden` |

There are no bitwise operator symbols. Every integer type has the methods
`bit_and`, `bit_or`, `bit_xor`, `bit_not`, `shift_left` and `shift_right`,
and the constants `min_value` and `max_value`. It also has `abs`, `min`, `max`
and `clamp(low: a, high: b)`, and `Int` has `pow`, `checked_div` and
`checked_rem`.

The divisor rule is checked before the program runs: a division by an `Int`
parameter is rejected until the parameter is a `Positive` or a guard rules
zero out. [Contracts and refinements](contracts.md) shows both.

`Float` comparison uses a total order, unlike IEEE 754 comparison in Go, Rust
and C.

```rust title="AGL"
module app

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let zero = -0.0
  let nan = 0.0 / 0.0
  io.console.print(f"{nan} {nan == nan} {nan > 1.0e300} {zero == 0.0} {1.0 / 0.0}")?
  return Ok(())
}
```

```text title="agl run"
NaN true true true inf
```

NaN equals itself and sorts after every other value, so a `Float` works as a
key and a list of them sorts the same way every time. A test for NaN is still
written `is_nan()`.

## What the compiler rejects

### Two numeric types under one operator

```rust title="AGL, rejected"
module app

pub fn scaled(n: Int) -> Float {
  n * 1.5
}
```

```text title="agl check"
src/main.agl:4:3-4:4: error[type-value-mismatch] expected `Float`, found `Int`
  docs: agl explain type-value-mismatch
```

Write the conversion: `n.to_float() * 1.5`.

### A conversion that can lose information

```rust title="AGL, rejected"
module app

pub fn narrow(n: Int) -> Int32 {
  Int32(n)
}
```

```text title="agl check"
src/main.agl:4:3-4:11: error[type-conversion-lossy] `Int` to `Int32` can lose information: write `Int32.of(n)`, which returns an `Option`, or `Int32.truncate(n)`, which keeps the low bits
  docs: agl explain type-conversion-lossy
```

Choose what happens to a value that does not fit: `Int32.of(n)` and handle
the `None`, or `Int32.truncate(n)`.

### A literal outside its type

```rust title="AGL, rejected"
module app

pub fn brightness() -> UInt8 {
  let level: UInt8 = 300
  return level
}
```

```text title="agl check"
src/main.agl:4:22-4:25: error[type-literal-unrepresentable] this literal is out of range for `UInt8`, which holds 0 to 255
  docs: agl explain type-literal-unrepresentable
```

Use a value in range, or a wider type.

### A conversion that converts nothing

```rust title="AGL, rejected"
module app

pub fn total(count: Int) -> Int {
  let step = Int32(3)
  return Int(count) + Int(step)
}
```

```text title="agl check"
src/main.agl:4:14-4:22: error[format-literal-conversion-redundant] a literal is not converted: write its type on the binding or let the context give it, as in `let x: Int32 = …`
  fix (safe): write `Int32` on the binding
    4:11-4:11 -> ": Int32"
    4:14-4:20 -> ""
    4:21-4:22 -> ""
  docs: agl explain format-literal-conversion-redundant
src/main.agl:5:10-5:20: error[format-conversion-redundant] this value is already `Int`, so `Int(…)` converts nothing
  fix (safe): remove the conversion to `Int`
    5:10-5:14 -> ""
    5:19-5:20 -> ""
  docs: agl explain format-conversion-redundant
```

`agl fix` applies both: it moves the type of a literal onto the binding, and
removes a conversion to the type the value already has.

## Coming from another language

| | AGL | Go | Rust |
| --- | --- | --- | --- |
| Default integer | `Int`, 64 bits | `int`, 32 or 64 bits by platform | `i32` for a literal with no other type |
| Overflow of `a + b` | Traps in every build | Wraps | Panics in a debug build, wraps in a release build |
| Wrapping on purpose | `a.wrapping_add(b)` | `a + b` | `a.wrapping_add(b)` |
| Checked | `a.checked_add(b)`, an `Option` | Compare by hand | `a.checked_add(b)`, an `Option` |
| Lossless conversion | `Int(small)` | `int64(small)` | `i64::from(small)` |
| Conversion that may not fit | `Int32.of(n)`, an `Option` | `int32(n)`, keeps the low bits | `i32::try_from(n)`, a `Result` |
| Keep the low bits | `Int32.truncate(n)` | `int32(n)` | `n as i32` |
| Integer to float | `n.to_float()` | `float64(n)` | `n as f64` |
| Float to integer | `f.round()`, `f.floor()`, `f.trunc()`, each an `Option<Int>` | `int(f)`, truncates | `f as i64`, truncates and saturates |
| Bitwise and | `a.bit_and(b)` | `a & b` | `a & b` |
| NaN equals itself | Yes | No | No |
| Division by zero | Rejected by the checker | A runtime panic | A panic |

`x += 1` and `x++` are `foreign-compound-assignment`: write `x = x + 1`.

## Not built yet

- `big.Int` in `std.big`, the integer of any size: `import std.big` is
  `import-module-unknown`. The specification leaves its interface undefined
  in version 0.1.

## Look it up

- `agl explain` prints each rule with an example and its fix:
  [`type-value-mismatch`](../toolchain/diagnostics/type.md#type-value-mismatch), [`type-conversion-lossy`](../toolchain/diagnostics/type.md#type-conversion-lossy),
  [`type-literal-unrepresentable`](../toolchain/diagnostics/type.md#type-literal-unrepresentable), [`type-operator-not-defined`](../toolchain/diagnostics/type.md#type-operator-not-defined),
  [`format-conversion-redundant`](../toolchain/diagnostics/format.md#format-conversion-redundant), [`format-literal-conversion-redundant`](../toolchain/diagnostics/format.md#format-literal-conversion-redundant),
  [`lex-number-invalid`](../toolchain/diagnostics/lex.md#lex-number-invalid), [`lex-number-not-canonical`](../toolchain/diagnostics/lex.md#lex-number-not-canonical),
  [`lex-number-suffix-invalid`](../toolchain/diagnostics/lex.md#lex-number-suffix-invalid), [`syntax-comparison-chain-forbidden`](../toolchain/diagnostics/syntax.md#syntax-comparison-chain-forbidden) and
  [`contract-divisor-zero`](../toolchain/diagnostics/contract.md#contract-divisor-zero).
- `agl query overflow <fn>` lists each integer operation of a function that
  keeps its overflow check.
- The [specification](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76),
  section 4, defines the numeric types, overflow and the conversions.
  Section 13 lists the methods.
- [Contracts and refinements](contracts.md) covers refinements such as `Positive` and the
  divisor rule. [Ranges](ranges.md) covers integer types in a `for` header.
- Tour lesson: [Values](../tour/02-values.md).
