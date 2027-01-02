# 7. Statements and expressions

!!! note "Draft 0.1, revision 1020, copied 2 January 2027"
    This page is a copy of the specification's text and is not edited here.
    The specification states the language; aglet does not build all of it
    yet. [Status](../status.md) lists what is built, and each page under
    [The language in brief](../language/index.md) has a "Not built yet"
    section where aglet is behind.

Blocks, `if` and `match` are expressions. Bindings, assignments and loops are statements. Evaluation is strict and left to right.

**Bindings and assignment.**

- `let pattern = expr` binds immutably. The pattern must match every value of the type (match-binding-pattern-refutable): a name, `_`, `()`, a tuple or record pattern, a newtype's pattern such as `UserId(n)`, or the pattern of a sum with one variant, each with sub-patterns that cannot fail. The same rule holds for the pattern of a `for` loop and for a lambda's tuple parameter.
- `var name = expr` declares a mutable variable.
- A type annotation is optional on both. It is required when the type cannot be inferred, as for `[]` or `None` (type-annotation-missing).
- `place = expr` assigns. The place must start at a `var` or a `mut` parameter and may then name fields (name-binding-immutable; a place that starts anywhere else, such as `mk().x`, is error syntax-assignment-target-invalid).
- **Shadowing is allowed.** A `let`, a `var`, a parameter or a pattern binding may reuse a name that is already visible, whether a local of an enclosing block, a parameter, a module item or an imported module. The new binding is the meaning of the name from its declaration to the end of its block, and the outer one is visible again after that. So adding a function or an import to a module never breaks a local elsewhere in it. Four cases remain errors (name-shadowing-forbidden): a name already bound earlier in the same block (a parameter belongs to the enclosing scope, so a function's top block may rebind it), one name bound twice in a single pattern or parameter list, a type parameter that reuses the name of a visible type, and a prelude name, which no binding or type parameter may reuse (an item that redefines a prelude name is name-prelude-redefinition-forbidden). A binding that is shadowed before it is read is reported as unused, like any other.
- An import names a module. An import whose last segment is a lower-case item of a module, as in `import pricing.lookup`, is import-item-forbidden and binds nothing.
- An unused local binding is error name-binding-unused and an unused import is error import-name-unused. import-name-unused's fix is safe. name-binding-unused's fix renames the binding to `_`: it is safe inside a pattern, and on a whole `let` or `var` it is safe only when the value is not a `Result`, a resource or a task, which `_` would discard. There is no fix when the value is one, and the fix is review when its type leaves that open, as for a type parameter. An unused `x is T` gets name-binding-unused with no fix, because no pattern tests a type without binding it.
- **A change that nothing reads** is error `name-change-unused`. It is reported when no path from a change to a `var` reaches a read of that variable. The next pass of an enclosing loop is such a path, but a `var` declared in the loop’s body is a new variable on each pass. The rule is about the variable, not each value it holds: an initial value, or a value overwritten before it is read, is not an error.
  - A *change* is an assignment to the variable or to a field of it. It is also a call that changes that variable and no other place, when the callee is pure (section 8) and the result is `()` or is dropped with `let _ =`.
  - Every other mention of the variable is a *read*. A closure reads what it captures where the closure is made, and a deferred call reads where it runs. A change does not read its own variable, so `n = n + 1` alone reads nothing. It does when its operands contain `?`, a jump, an `assert`, a call that is not pure, or a change to another variable. `let _ = e` reads nothing when `e` makes no call.
  - A path ends at a trap. A change that is never made, after a `return` or with an operand of type `Never`, is not reported. The code after a loop counts as reachable from it.
  - A change to a place whose type does not implement `Data` (section 6) is exempt, because it can release a handle, which a program can see (section 10). So is the body of a `bench`.
  - It is reported once for each variable, at the first such change, with no fix. When the variable was bound from another place, the message names that place.

  ```
  for row in rows {
    var r = row
    r.push(0)      // name-change-unused: r is a copy of row
  }
  ```

**Control flow.**

| Form | Rule |
| --- | --- |
| `if c { a } else { b }` | `c` is a `Bool`. Used as a value it needs `else`, and both branches have one type. Without `else` its type is `()` |
| `match e { p => x, }` | Arms are tried in order. Together they must cover every value (match-arms-not-exhaustive; a match too large to check is match-coverage-uncheckable; the arms its fix adds bind nothing), and each must be reachable (match-arm-unreachable). There are no guards |
| `for p in e { }` | `e` is a `List`, a `Set`, a `Seq`, or a `Map`, which yields `(key, value)`. The loop walks the value `e` had when the loop began |
| `for i in a..<b { }` | Counts over any integer type. `..=` includes the end. The rules follow this specificationle |
| `while c { }` | `c` narrows the body (section 12). |
| `while let Some(p) = e { }` | Evaluates `e`, an `Option`, before each pass. `Some` binds `p` and runs the body. `None` ends the loop. No other pattern is allowed (match-loop-pattern-invalid) |
| `break`, `continue` | Act on the innermost loop, or on the loop a label names. The rules for labels follow this specificationle. Outside a loop, or in a lambda or function nested inside one, they are error syntax-enclosing-loop-missing |
| `return e` | Leaves the enclosing function or closure |

**Ranges.** A range between two bounds always says whether it includes its end. `a..<b` stops before `b`, and `a..=b` includes it. This holds in a `for` header, in a pattern and in a refinement. A bare `a..b` is error `syntax-range-end-ambiguous`, and the safe fix writes `a..<b`. So is a bare `..` with only an upper bound, as in `Int in ..10`, and the fix writes `..<10`. The bare form is legal only where there is no upper bound: `Int in 0..`, or `T in ..` with neither bound, as in `type W<T> = T in ..`, where no literal bound can be written over a type parameter.

**Integer types in ranges.** The rule is the same for every integer type: `Int`, the sized types from `Int8` to `UInt64`, and any refinement of one, such as `Byte` or `Positive`. Four rules settle the type of a range:

1. Both bounds have one integer type. A refinement is read at its base type, so a `Byte` bound and an `Int` bound agree.
2. A literal bound takes the type of the other bound. With two literals, the type is that of the matched value in a pattern, the base type in a refinement, and `Int` in a `for` header.
3. Bounds of two different integer types are error `type-range-bounds-mismatch`. The fix converts the narrower bound with `T(value)` where that is lossless (section 4).
4. A literal bound that does not fit the type is type-literal-unrepresentable.

In a `for` header the bounds are evaluated once, before the first pass. The loop name has the type of the bounds, and its interval runs from the start to the last value visited (section 12). The loop ends after that value without computing the next one, so `for b in UInt8.min_value..=UInt8.max_value { }` runs 256 times and neither traps nor wraps. When the start is past the end, or equal to it under `..<`, the body does not run.

The reason is that `..` does not mean one thing across languages. It leaves the end out in Rust and Zig, and includes it in Kotlin, Ruby and Haskell. A reader or a model brings one habit or the other, and the mistake is an off-by-one error that compiles. Swift, Odin and newer Kotlin write the excluding form as `..<` for the same reason.

**A loop with no condition.** `for { }` repeats until a `break` or a `return` leaves it. It is the only form: `while true { }` is not canonical (`format-loop-condition-redundant`), and `agl fix` rewrites it. A `for { }` that no `break` acts on has type `Never`; one that a `break` acts on, a labelled `break` from a nested loop included, has type `()`, as every other loop does.

**Loop labels.** A loop may carry a label, which is a name and a colon before `for` or `while`. `break name` and `continue name` act on the loop with that label. The rule says exactly when a label is written, so each loop still has one form.

- A `break` or `continue` that leaves through a `match` or a `select`, or that acts on a loop other than the innermost, must name its loop (syntax-loop-label-missing). The safe fix adds the label.
- Everywhere else the bare form is the only form: directly in the loop's body, or inside `if` and `guard`. A label that no `break` or `continue` needs, or a name that labels no enclosing loop, is error syntax-loop-label-unused or syntax-jump-label-unknown, and the safe fix removes it, except where the bare jump left behind would need a name (syntax-loop-label-missing), or where the name sits inside a labelled loop and may be a misspelt label: there it offers no fix, and that loop's label gets no syntax-loop-label-unused of its own, so a fix never changes which loop a jump leaves. A jump in a loop's header is outside that loop, so the loop it acts on is its innermost one and it takes the bare form.
- A label is in scope only inside its loop. It must differ from the label of every enclosing loop (syntax-loop-label-duplicate, with no fix).

The label is required at the two places where a reader could be wrong about what ends. In Go a bare `break` inside `select` leaves only the `select`, and in C, Java and Swift the same holds for `switch`. Here `match` and `select` are expressions and `break` never stops at one, but a reader or a model with those habits cannot be expected to know that, so the code says which loop it leaves.

```text
listen: for {
  select {
    m = rx.recv(g.io) => {
      guard let Some(n) = m else { break listen }
      seen.push(n)
    },
    _ = g.io.clock.after(time.seconds(5)).recv(g.io) => { break listen },
  }?
}
```

**Patterns.**

| Pattern | Matches |
| --- | --- |
| `_` | Anything, and binds nothing |
| `name` | Anything, and binds it |
| `42`, `"x"`, `true`, `1..=9` | An equal literal, or an integer or a character in the range. A range pattern works on every integer type and on `Char`, and its bounds are literals of the matched value's type. Float literals are not patterns |
| `Some(x)`, `Priced(total, expires)`, `Priced(total: t, ..)` | A variant or a record. `..` skips the remaining fields |
| `(a, b)` | A tuple |
| `e is inventory.Error` | One member of an error union. It binds `e` at that member's type |

A `_` or bare-name arm over a sum type is legal. `agl query wildcards` lists every one, because such an arm hides variants added later.

**Expressions.**

- **Order.** The receiver is evaluated first, then the arguments as written. Binary operands go left then right. `&&` and `||` skip the right operand when the left decides.
- **Precedence**, lowest first: `||`, `&&`, comparison, `+ -`, `* / %`, unary `- !`, postfix `. () ?`. Comparison does not associate, so `a < b < c` is a syntax error.
- **Block value.** The value of an `if` branch, a `match` arm or any block used as an expression is its final expression, or `()` when it has none. **Function results.** The body of a function or closure returns in one of two ways, and its shape decides which. A body that is a single expression returns that expression, as in `fn(u) { u.name }`. A body that contains any statement returns with `return`. In such a body a final bare expression is an expression statement, so one that has a value is error call-return-missing, and the safe fix adds `return`. When that value's type also does not match the result, the mismatch is reported as well, since it is a second mistake: adding `return` leaves it. A body of the form `{ return x }` is not canonical (format-return-redundant); agl fix removes the `return`. A function whose result is `()` needs no `return`, so a `return` with no value, or `return ()`, as a body's last statement is not canonical either, and the formatter removes it.
- **Never.** `return`, `break`, `continue`, `todo`, `assert false, "..."` and a `for { }` that no `break` acts on have type `Never`. A block whose last statement has type `Never` has type `Never`. A closure whose body has type `Never` and whose result nothing else decides has result `()`.
- **Discarding.** An expression statement must have type `()` or `Never` (call-value-unused). `let _ = expr` discards any other value, but not a `Result`, a resource or a `Task` (call-discard-forbidden).
- **Propagation.** `expr?` on a `Result<T, E>` yields the `T`, or returns `Err` from the enclosing function, whose error set must include every member of `E`. On an `Option<T>` it yields the `T` or returns `None`. The two do not mix (call-propagate-result-mismatch). Inside a closure, `?` returns from the closure.
- **`todo`** type-checks anywhere, traps when reached, and is rejected by `agl build --release` (call-release-todo-forbidden).
- **`assert cond, "reason"`** traps when `cond` is false.
- **No indexing syntax.** `xs.get(i)` returns an `Option`. `xs.update(i, fn(mut x) { ... })` changes an element in place, and `xs.update_all(fn(mut x) { ... })` changes every element (section 13). Tuples are taken apart by pattern.
- **Collections.** `[a, b, c]` builds a `List`. `Map.from([(k, v)])` and `Set.from([a, b])` build the others.
- **Ranges are not values.** `..<`, `..=` and the open-ended `..` appear only in `for` headers, patterns and refinements.
- **Record update.** `Config(port: 8080, ..base)` builds a new record that has the fields written and takes every other field from `base`. `..` already means “the remaining fields” in a pattern, and it means the same here. `base` has the record’s own type, it comes last, and it is not changed. At least one field is written, and writing every field makes the base useless (`call-update-rest-unused`). The fields are evaluated as written and then the base. Unchanged fields share storage with the base, so the update copies nothing large. The type’s invariant is checked on the result (section 12). Outside its module a `pub opaque` type cannot be updated, as it cannot be constructed, and a resource type cannot be updated at all. Only record types have the form in 0.1. Without it, a copy with one field changed names every field, and breaks when a field is added.

A fact known to be impossible is written as an assertion:

```text
let owner = match accounts.get(id) {
  Some(found) => found,
  None => {
    assert false, "id was validated by the caller"
  },
}
```

**Iteration.** Iteration follows the purity line. A pure sequence is a value of type `Seq<T>`. An effectful source is pulled one item at a time through a capability.

|  | Pure | Effectful |
| --- | --- | --- |
| What it is | A `Seq<T>` value | A method that returns `Result<Option<T>, E>` |
| Loop | `for x in items { }` | `while let Some(x) = source.recv(io)? { }` |
| Ends when | The sequence runs out | The method returns `Ok(None)` |
| Defined by | Any function that returns a `Seq<T>` | Any type with such a method |
| In the library | `xs.seq()`, `Seq.range`, `Seq.unfold` | `Receiver.recv`, `Reader.read_line`, `Console.read_line` |

There is no iterator interface and no `yield`. A type makes itself iterable by offering a method that returns a `Seq`.

A `Seq<T>` obeys six rules:

1. It is an immutable description of zero or more values, and it may be unbounded. Nothing is computed until a `for` loop or a consuming method asks.
2. Adapters such as `map`, `filter` and `limit` return a new `Seq` and run nothing. Consumers such as `fold`, `find` and `to_list` traverse it.
3. Every function given to a `Seq` is pure (section 8), so the order and timing of evaluation cannot be observed, except through a trap. The pull order in section 13 fixes when a trap can happen.
4. It can be traversed any number of times. Each traversal starts at the beginning and yields the same values.
5. It holds function values, so it does not implement `Data`. It has no `==`, cannot be a message or the contents of a `Locked` cell, and cannot be encoded. Call `to_list()` first.
6. Building a chain allocates once per adapter, and so does each traversal. Nothing is allocated per element beyond what the supplied functions allocate.

`Seq.unfold(start, step)` defines a sequence from a state and a pure step. `step` returns `None` to stop, or `Some((item, next_state))` to yield an item and continue.

```text
fn powers_of_two(limit: Positive) -> Seq<Int> {
  Seq.unfold(1, fn(n) {
    if n < limit {
      Some((n, n * 2))
    } else {
      None
    }
  })
}

// in the module's test file
fn test_powers_stop_at_the_limit(t: Test) {
  t.equal(powers_of_two(20).to_list(), want: [1, 2, 4, 8, 16])
}

pub fn low_stock(counts: Map<Sku, Natural>, threshold: Natural) -> Seq<Sku> {
  counts.seq()
    .filter(fn((_, count)) { count < threshold })
    .map(fn((sku, _)) { sku })
}
```

A closure parameter may be a tuple pattern, as in `fn((sku, _))`.

An effectful source keeps the capability and the error visible at the loop:

```text
fn drain(io: Io, inbox: Receiver<Order>, ledger: mut Ledger) -> Result<(), Cancelled> {
  while let Some(order) = inbox.recv(io)? {
    ledger.record(order)
  }
  return Ok(())
}
```

`while let` accepts only `Some`. A form that matched `Ok` would end the loop on an error and drop it. There is no `if let`; `match` covers every other case, and an early exit uses the guard form below.

**Guard.** `guard let` binds the success of an `Option` or a `Result`, or leaves. It keeps the main path of a function unindented.

```text
guard let Some(stock) = inventory.get(sku) else {
  return Ok(OutOfStock(sku: sku))
}
guard let Ok(sku) = Sku.parse(sku_text) else problem {
  io.log.warn(f"bad sku: {problem}")
  return Ok(Unavailable)
}
```

- The pattern is `Some(p)` or `Ok(p)`, where `p` cannot fail to match. A `p` that can fail to match is error match-guard-pattern-refutable, and any other pattern is error match-guard-pattern-invalid. A value with more cases uses `match`.
- The names bound by `p` are in scope for the rest of the enclosing block.
- The `else` block has type `Never`: it ends in `return`, `break`, `continue`, a trap, or a `for { }` that no `break` acts on. A block that can fall through is error match-guard-not-diverging.
- With `Ok(p)`, the `else` must name the error, as in `else problem { ... }`. The name is an ordinary binding, so leaving it unused is name-binding-unused. Writing `else _ { ... }` gives the error no name and follows the rules of section 9, “Dropping an error”, as `Err(_)` does in a `match`.
- With `Some(p)`, the `else` takes no name.
- A plain `let` with a pattern that can fail is still error match-binding-pattern-refutable. For `let Some(p) = e` its diagnostic offers `guard let Some(p) = e else { todo }` as a review fix. For `let Ok(p) = e` in a function that returns a `Result`, it offers `let p = e?` as a review fix. Otherwise it offers none.

**Defer.** `defer call` states, where a resource is acquired, the call that finishes it. The call runs when the enclosing block exits normally. Section 10 gives the rules.

**Select.** `select` waits on several channel operations and makes exactly one of them. In the grammar a `SelArm` holds a `Postfix`; that expression must end in a call to `recv` or `send` on a channel. Section 11 gives the rules.
