# 4. Types

!!! note "Draft 0.1, revision 1020, copied 2 January 2027"
    This page is a copy of the specification's text and is not edited here.
    The specification states the language; aglet does not build all of it
    yet. [Status](../status.md) lists what is built, and each page under
    [The language in brief](../language/index.md) has a "Not built yet"
    section where aglet is behind.

Every value has one static type. There is no `null`, no `any` and no cast.

| Type | Values | Notes |
| --- | --- | --- |
| `Int` | 64-bit signed integers | The default integer type. Overflow traps |
| `Float` | IEEE 754 binary64 | `==` and `<` use a total order: NaN equals itself and sorts last, and `-0.0 == 0.0` |
| Float32 | IEEE 754 binary32 | The same ordering rules as Float |
| Int8, Int16, Int32 | Signed integers of that many bits | Overflow traps. For layouts, protocols and foreign code |
| UInt8, UInt16, UInt32, UInt64 | Unsigned integers of that many bits | Overflow traps, and so does subtracting below zero |
| `Bool` | `true`, `false` | No truthiness |
| `Char` | One character: a Unicode scalar value, 0 to 0x10FFFF without the surrogates | Not a number: it has no arithmetic. Ordered by code point |
| `String` | Unicode text, UTF-8 | Immutable. `len()` counts scalar values |
| `Bytes` | Byte strings | Immutable |
| `()` | Unit | One value, also written `()`. Defined below |
| `(A, B, ...)` | Tuples of two or more | Taken apart by pattern only |
| `List<T>` | Ordered sequence |  |
| `Map<K, V>` | Hashed map | `K` must implement `Data`. Iteration order is not specified (section 13) |
| `Set<T>` | Hashed set | `T` must implement `Data`. Iteration order is not specified (section 13) |
| `Seq<T>` | Lazy sequence, possibly unbounded | Computed on demand. It holds functions, so it is not `Data` (section 7) |
| `Option<T>` | `Some(value: T)` or `None` |  |
| `Result<T, E>` | `Ok(value: T)` or `Err(error: E)` |  |
| `Ordering` | `Less`, `Equal`, `Greater` |  |
| `Never` | No values | The type of `return`, `todo` and a failed `assert` |
| `fn(A, B) -> C` | Function values | Closures capture plain values and handles (section 5) |

**Numeric types.** There are eight integer types and two float types. Each is a machine type with a fixed size, so the cost of arithmetic can be read from the source.

| Type | Size | Range |
| --- | --- | --- |
| `Int8`, `Int16`, `Int32`, `Int` | 8, 16, 32 and 64 bits, signed | -2^(n-1) to 2^(n-1) - 1 |
| `UInt8`, `UInt16`, `UInt32`, `UInt64` | 8, 16, 32 and 64 bits, unsigned | 0 to 2^n - 1 |
| `Float32`, `Float` | 32 and 64 bits | IEEE 754 binary32 and binary64 |

- `Int` is the 64-bit signed integer and `Float` is the 64-bit float. There is no `Int64` or `Float64`, because one type has one name.
- Use `Int` and `Float` by default. Reach for a sized type when a layout, a wire format or a foreign signature fixes the width.
- Both operands of an operator have the same type. Nothing widens or converts implicitly; every conversion is written out, in one of the forms below.
- A literal takes its type from context: `let level: Int32 = 3`.

**Overflow.** An integer operation whose result does not fit its type traps with `Overflow`. This covers `+`, `-`, `*`, negation, `abs`, `pow` and the division of the smallest signed value by -1. It holds in every build, release included. Nothing wraps silently.

- Where the interval rules in section 12 prove that a result fits, the check is not emitted. A range type is therefore a way to remove checks, not a requirement.
- Code that wants a different behavior says so by name: `checked_add` returns an `Option`, and `wrapping_add` computes modulo 2^n.
- Floats do not trap. They follow IEEE 754, and produce infinities and NaN.
- `agl query overflow <fn>` lists each operation in a function that keeps its check.

```text
// Every integer type T
fn checked_add(self, other: T) -> Option<T>     // also checked_sub, checked_mul
fn wrapping_add(self, other: T) -> T            // also wrapping_sub, wrapping_mul
fn bit_and(self, other: T) -> T                 // also bit_or, bit_xor
fn bit_not(self) -> T
fn shift_left(self, count: Natural) -> T        // bits shifted out are lost
fn shift_right(self, count: Natural) -> T       // fills with the sign bit on signed types
T.min_value, T.max_value                        // constants

// A conversion that cannot lose information: the target type applied to the value
Int32(small)                                    // small: Int8, Int16, UInt8 or UInt16. See the rule below

// Every other conversion goes through Int
fn to_int(self) -> Int                          // every integer type except UInt64
fn to_int(self) -> Option<Int>                  // UInt64: None above Int.max_value
T.of(value: Int) -> Option<T>                   // None when the value does not fit
T.truncate(value: Int) -> T                     // keeps the low bits
fn to_float(self) -> Float                      // integers: the nearest value; Float32: exact
Float32.nearest(value: Float) -> Float32
```

**Lossless conversions.** `T(value)` converts a number or a character to the type `T` when every value of the source type is also a value of `T`. It cannot fail, it returns a `T` and not an `Option`, and it compiles to a sign or zero extension, or to nothing.

| From | To |
| --- | --- |
| A signed integer | A wider signed integer: `Int8` to `Int16`, `Int32` or `Int`; `Int16` to `Int32` or `Int`; `Int32` to `Int` |
| An unsigned integer | A wider unsigned integer, or a signed integer that is strictly wider: `UInt8` to `UInt16`, `UInt32`, `UInt64`, `Int16`, `Int32` or `Int`; `UInt16` to `UInt32`, `UInt64`, `Int32` or `Int`; `UInt32` to `UInt64` or `Int` |
| `Float32` | `Float` |
| An integer literal | Any integer type it fits (type-literal-unrepresentable when it does not), but written as a type on the binding, as the bullets below say |
| `Char` | `Int`, `UInt32`, `Int32` or `UInt64`: its code point |

- Any other pair is error type-conversion-lossy. The diagnostic names the forms that say what happens to a value that does not fit: `T.of(n)`, which returns an `Option`, and `T.truncate(n)`, which keeps the low bits.
- A conversion to the type the value already has is not canonical (`format-conversion-redundant`), and `agl fix` removes it. So is a conversion of a number literal (`format-literal-conversion-redundant`): the type goes on the binding or comes from the context, as in `let x: Int32 = 3`, not `let x = Int32(3)`, and `agl fix` rewrites it. The formatter does neither, since each changes the code (section 14). A refinement counts by its range, so `Int32(b)` with `b: Byte` is lossless, and a refinement converts to its base type, as in `Int(p)`. An integer literal never takes a float type (`type-value-mismatch`): write `3.0`.
- This is not a cast. A cast uses one notation for conversions that keep the value and conversions that change it. `T(value)` exists only for the first kind, so the language still has no cast.

`Int('a')` is the way to write a code point. Nothing converts to `Char` by `Char(x)`: `Char.of(n)` gives the character with code point `n`, or None.

- Bitwise work has no operator symbols. `|` belongs to types and patterns, and the methods are searchable.
- A shift by the width of the type or more gives 0, or all sign bits for a signed right shift. It does not trap.
- `Natural`, `Positive` and `Byte` stay range types over `Int`. A range type may be written over any integer type, as in `type Channel = UInt8 in 1..=16`, and its bounds must fit that type (type-literal-unrepresentable). With no upper bound written, the bound is the base type's `max_value`.
- Integers of any size are a library type, `big.Int` in `std.big`. Its interface is not defined in 0.1.
- Generated test values for a numeric type include its smallest and largest values. `std.json` writes every numeric type as a number, except NaN and the infinities, which it writes as the strings `"NaN"`, `"Infinity"` and `"-Infinity"` and reads back from them.

**The unit type.** `()` is the type of an operation that finishes and has nothing to hand back. It has exactly one value, also written `()`, and that value carries no information. It does the job of `void` in C and Go and of `Void` in Swift. Unlike C's `void` it is a real type, so it can fill a type parameter: `Result<(), E>` is a result whose success has no payload.

| Where `()` appears | Rule |
| --- | --- |
| A function with no `->` | Its result type is `()`. A declaration never writes `-> ()`; the formatter removes it. A function type must write it, as in `fn(Io) -> ()` |
| A block with no final expression | Its value is `()` |
| An `if` with no `else` | Its type is `()` |
| An expression statement | Its type must be `()` or `Never` (call-value-unused) |
| Success with no payload | `Result<(), E>`, returned with `Ok(())` |

- It is plain data. It implements `Data` and `Show`, it shows as `()`, and `() == ()` is always true. It may be stored, sent between tasks and used as a type argument.
- The pattern `()` matches it, so `Ok(())` can be written in a `match`.
- It is not a tuple. Tuples have two or more elements, and there is no one-element tuple.
- `std.json` writes it as an empty array, so `Some(())` and `None` stay distinct.
- It has no other spelling. `void`, `Void` and `Unit` are not names in the language.

Three types are easy to confuse with it:

| Type | Values | Says |
| --- | --- | --- |
| `()` | One | The operation finished and returns nothing |
| `Never` | None | Control does not come back: `return`, `break`, a trap |
| `Option<T>` | `None` or `Some(value)` | A value might have been there and is not |

User types come in four forms:

- **Record.** `type Cart = { items: List<LineItem>, owner: UserId }`. Built with the type name, `Cart(items: [], owner: id)`. Fields are read with `.`.
- **Sum.** `type Quote = | Priced(total: Money, expires: time.Instant) | OutOfStock(sku: Sku) | Unavailable`. Closed, and read only by `match`.
- A variant may share its type's name, as in the prelude's `type Cancelled = | Cancelled`. A sum has no integer value per variant, no way to list or count its variants, and no derived `Ord` or `Show`. Write the method and an `impl` line when one is needed; `string.debug` is the only text a sum gets for free.
- **Newtype.** `type UserId = new Int`. A distinct type that starts with none of its base type’s methods, built with `UserId(7)` and read with `.value`.
- **Refinement.** `type Percent = Int in 0..=100`. Section 12 gives the checking rules.

Four rules apply to all of them:

- A constructor with one field takes it positionally, and may be used as a function value. With two or more, every field is labeled, in declaration order, and the constructor is not a value: `let make = Size` is error name-constructor-value-forbidden, and the fix writes a lambda such as `fn(w, h) { Size(width: w, height: h) }`. A call or a pattern that writes such a constructor positionally, with as many parts as it has fields and none labeled, gets a safe fix that labels part i with field i: `Plus(Num(1), x)` becomes `Plus(left: Num(1), right: x)` and the pattern `Plus(l, r)` becomes `Plus(left: l, right: r)`. A pattern part already named after its field stays bare, and one whose name is never used becomes `field: _`. There is no fix when the count differs, when labeled and positional parts are mixed, or when a bare part is the name of another field, as in `Plus(right, l)`, which reads as a swap.
- There are no type aliases. A sum has two or more variants, or one variant written with a leading `|`.
- Type parameters may carry interface bounds, as in `<T: Ord + Show>`. Generic code is monomorphized.
- There are no higher-kinded types and no associated types.

**Error unions.** `A | B` is a type only as the error argument of `Result`; anywhere else, an `impl` target included, it is error type-union-misplaced. Its members are distinct nominal types: each is a type declared with `type`, and any other member is error type-union-member-invalid. A refinement counts as its base type, and naming one type twice is error type-union-member-duplicate. A value of a member type is a value of the union. Match on one with `e is inventory.Error => ...`.

**Subtyping** exists in three places and nowhere else:

1. A refinement is a subtype of its base type.
2. `Never` is a subtype of every type.
3. `Result<T, E1>` is a subtype of `Result<T, E2>` when the members of `E1` are a subset of the members of `E2`.

There are no implicit numeric conversions. Use `x.to_float()`, `f.round()`, `f.floor()` and `f.trunc()`.

**Equality and hashing.** `==` and `!=` are structural, built in, and cannot be overridden. They exist for every type that implements `Data`: one whose values can hold no function, handle, resource or second-class value (section 6). Hashing is structural on the same types.
