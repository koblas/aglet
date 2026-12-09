---
hide:
  - toc
---

# Data and matching

Go has no sum types. A closed set of cases is an interface plus a type switch,
and the compiler never checks that the switch covers them all. Rust's `enum`
is the model AGL follows, with exhaustive `match` and data on each variant.
AGL keeps that and removes the choices around it. Every variant has the same
shape: named fields, passed positionally when there is only one. Equality,
debug text, JSON and test generators come for free, with no derives to write.
Values are values, with no references or `Box` to manage.

The program describes a user-interface event. It is adapted from Rust by
Example's [Enums](https://doc.rust-lang.org/rust-by-example/custom_types/enum.html)
and Go by Example's [Enums](https://gobyexample.com/enums).

## Go

<div class="compare-row" markdown>

```go title="Go"
type WebEvent interface{ isWebEvent() }

type PageLoad struct{}
type KeyPress struct{ Key rune }
type Click struct{ X, Y int64 }

func (PageLoad) isWebEvent() {}
func (KeyPress) isWebEvent() {}
func (Click) isWebEvent()    {}

func inspect(e WebEvent) string {
    switch ev := e.(type) {
    case PageLoad:
        return "page loaded"
    case KeyPress:
        return fmt.Sprintf("pressed '%c'.", ev.Key)
    case Click:
        return fmt.Sprintf("clicked at x=%d, y=%d.", ev.X, ev.Y)
    default:
        return "unknown event"
    }
}
```

<div class="compare-notes" markdown>

<p class="compare-label">Gains</p>

- It needs nothing beyond structs and interfaces, which every Go reader
  already knows.
- The unexported `isWebEvent` method seals the set: other packages cannot add
  a case.

<p class="compare-label">Costs</p>

- The compiler does not check that a type switch covers every case, so a
  `default` arm is needed. Linters such as `go-check-sumtype` can check it.
- Add a variant and every switch still compiles. Missed cases show up at run
  time.
- The `WebEvent` value can be `nil`.
- Go's other enum idiom, `iota` constants, is a named integer type. An
  untyped constant in range, or an explicit conversion, gives a value that
  matches no case.

</div>
</div>

## Rust

<div class="compare-row" markdown>

```rust title="Rust"
#[derive(Debug, Clone, PartialEq)]
enum WebEvent {
    PageLoad,
    KeyPress(char),
    Click { x: i64, y: i64 },
}

fn inspect(event: &WebEvent) -> String {
    match event {
        WebEvent::PageLoad => "page loaded".to_string(),
        WebEvent::KeyPress(c) => format!("pressed '{c}'."),
        WebEvent::Click { x, y } => {
            format!("clicked at x={x}, y={y}.")
        }
    }
}

#[test]
fn click() {
    let e = WebEvent::Click { x: 20, y: 80 };
    assert_eq!(inspect(&e), "clicked at x=20, y=80.");
}
```

<div class="compare-notes" markdown>

<p class="compare-label">Gains</p>

- The set is closed and `match` is exhaustive. Add a variant and every match
  that misses it fails to compile, unless that match has a `_` arm.
- Variants carry data with no allocation or indirection.

<p class="compare-label">Costs</p>

- There are three variant shapes, unit, tuple and struct, each with its own
  syntax to build and to match.
- `==`, `{:?}`, cloning and serialization each need a `derive`. A missing
  one is an error at the use site, which names the derive to add.
- `&WebEvent` versus `WebEvent` is a choice at every signature.
- A recursive variant needs `Box`.

</div>
</div>

## AGL

<div class="compare-row compare-row--agl" markdown>

<div markdown>

```rust title="AGL"
module app

type WebEvent =
  | PageLoad
  | KeyPress(key: String)
  | Click(x: Int, y: Int)

fn inspect(event: WebEvent) -> String {
  match event {
    PageLoad => "page loaded",
    KeyPress(key) => f"pressed '{key}'.",
    Click(x, y) => f"clicked at x={x}, y={y}.",
  }
}
```

```rust title="src/main_test.agl"
module app

fn test_inspects_events(t: Test) {
  t.equal(inspect(Click(x: 20, y: 80)), want: "clicked at x=20, y=80.")
  t.equal(inspect(KeyPress("x")), want: "pressed 'x'.")
}
```

<!-- agl: run check -->
<!-- agl: run test -->

</div>

<div class="compare-notes" markdown>

<p class="compare-label">Gains</p>

- Every variant has one shape: named fields, labelled when there are several.
  A pattern names the fields in declaration order: `Click(y, x)` is
  `match-field-order-invalid` and `Click(a, b)` is `match-field-unknown`, so
  swapping two fields of one type cannot silently swap the values.
- `match` must cover every variant (`match-arms-not-exhaustive`), and an arm that can never match
  is an error (`match-arm-unreachable`). After a variant is added, `agl fix` adds a `todo` arm
  to every match that misses it.
- `==`, `string.debug`, JSON and test generators come for free for any type
  that holds plain data. There is nothing to derive.
- A type can refer to itself with no `Box`, and values are never references.

<p class="compare-label">Costs</p>

- There are no or-patterns and no guards (both are `syntax-token-unexpected`),
  so cases that share an arm are written out, and a condition becomes an `if`
  inside the arm.
- A variant has no integer value, there is no way to list a type's variants,
  and `Show` and `Ord` are written by hand: without the `impl`, `f"{event}"`
  is `type-bound-not-satisfied` and `<` is `type-operator-not-defined`.
- There is no `if let` (`foreign-if-let`). One case is a `match` with a `_`
  arm or a `guard let`. A `_` arm can hide a variant added later, and
  `agl query wildcards`, which would list every such arm, is not built yet.
- The test is in a second file, `src/main_test.agl`. Rust keeps it in the
  file it checks.

</div>
</div>
