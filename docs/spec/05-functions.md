# 5. Functions

!!! note "Draft 0.1, revision 1020, copied 2 January 2027"
    This page is a copy of the specification's text and is not edited here.
    The specification states the language; aglet does not build all of it
    yet. [Status](../status.md) lists what is built, and each page under
    [The language in brief](../language/index.md) has a "Not built yet"
    section where aglet is behind.

Every function signature is fully annotated: parameter types, the return type (omitted only for `()`), and contracts. Types are inferred only inside a body.

```text
pub fn transfer(io: Io, ledger: mut Ledger; from: AccountId, to: AccountId, amount: Money)
  -> Result<Receipt, LedgerError | Cancelled>
  requires amount > Money.zero
{
  ...
}

// call site
transfer(io, mut ledger, from: a, to: b, amount: m)?
```

**Parameters.**

- Parameters before `;` are positional. Parameters after `;` are labeled at every call, in declaration order.
- Two positional parameters must not have the same declared type (call-positional-type-duplicate). The receiver does not count. A `Bool` parameter must be labeled (call-bool-label-missing).
- One call must not pass the same variable as `mut` twice, or as `mut` or `take` and by read at once (call-arguments-overlapping). Overlap is judged by the root variable, so `f(mut p.a, mut p.b)` is call-arguments-overlapping. A read argument counts only when it is itself a place: in `f(mut xs, xs.len())` the read is finished before the call, and the call is accepted. `pair(h, b: take h)` lends `h` and gives it away in one call, and is call-arguments-overlapping. A sub-expression changes a variable while it is evaluated when it passes it as `mut` or `take` to a nested call, gives it away in any other way (moving a resource into a constructor or a `let`, for example), or assigns it. Wherever sub-expressions are evaluated in sequence (a call's arguments and receiver, an operator's operands, the elements of a list or tuple, the fields of a record, the placeholders of an `f` literal), no other of them may read, change, or pass as `mut` or `take` a variable with the same root. So `set(mut c, bump(mut c))`, `c.add(bump(mut c))`, `plus(c, bump(mut c))`, `c.plus(bump(mut c))`, `g(bump(mut c), bump(mut c))`, `c + bump(mut c)`, `c.n + bump(mut c)`, `[c.n, bump(mut c)]`, `f"{c.n}{bump(mut c)}"` and `lend(h, b: Holder(h).done())` are call-arguments-overlapping, and the fix binds the inner call with `let` first. `f(mut xs, xs.len())` stays accepted, because no argument changes `xs` while it is evaluated. No variable's value therefore depends on the order in which sub-expressions are evaluated; effects through capabilities happen left to right (section 7).
- A method's receiver is written `self`, `mut self` or `take self`, and takes no marker at the call. A receiver is only the first parameter of a method, which is a function declared on a type as in `fn Money.percent(self, pct: Percent)`, or of a function in an interface; self anywhere else, in a free function or after another parameter, is error name-self-misplaced at self. `take self` is only for resource types and tasks (resource-take-target-invalid); the fix writes `self`.

| Mode | Declared | At the call | Meaning |
| --- | --- | --- | --- |
| Read (default) | `x: T` | `f(x)` | The callee sees the value and cannot change the caller's copy |
| Mut | `x: mut T` | `f(mut x)` | The callee may change it in place. The argument must be a `var`, a `mut` parameter, or a field path of one |
| Take | `x: take T` | `f(take x)` | The callee consumes it. Only for resource types and tasks (section 10) |

**Type parameters.** `fn first<T>(xs: List<T>) -> Option<T>`. Type arguments are inferred from the arguments. Write them when inference has nothing to go on: `json.decode<Order>(text)`.

**Closures.** `fn(x) { x + 1 }`. Parameter types come from the expected function type, or are written out; a parameter with neither is error closure-parameter-type-missing, and the fix writes its type. A closure captures by value, and only plain values and handles, apart from the `Task` a `within` or `shielded` literal may capture (section 8). A function literal may use a resource only where section 10 allows.

- It must not capture a capability (closure-capability-capture-forbidden). A closure that needs authority receives it as a parameter.
- It must not assign to a captured variable (closure-capture-immutable). It works on its own copy. A later change to the variable does not reach that copy.
- A function literal written directly as the body of a library `update` or `update_all` method (section 13) captures each field path it names, in literals inside it too, and a whole variable only where it uses the whole variable, as in `self.total()`. In `self.rows.update(i, fn(mut row) { row.push(self.width) })` it captures `self.width`, so `self.rows` gains no owner.

**Methods and associated items** are top-level functions and constants that name their type before the dot. No block encloses them.

```text
pub let Money.zero: Money = Money(cents: 0, currency: Usd)

pub fn Money.usd(amount: Int) -> Money {
  Money(cents: amount * 100, currency: Usd)
}

pub fn Money.percent(self, pct: Percent) -> Money {
  Money(cents: self.cents * pct / 100, currency: self.currency)
}
```

- `Money.zero` and `Money.usd(200)` are associated items. `price.percent(25)` is a method call.
- A method, an associated function or an associated constant of `T` must be in the module that defines `T`, in any of its files (`type-method-misplaced`). A type has one item of each name (`type-method-duplicate`); there is no overloading. On a generic type the owner lists the type’s parameters, as in `fn Pair<T>.swap(self) -> Pair<T>`.
- A method call `x.name(...)` looks only at the methods of the type of `x`. A refinement has its own methods and those of every level of its base chain, and the same name at two levels is error `type-method-duplicate`. A newtype has only its own, and reaches its base type’s through `.value`. Where the type is a type parameter, the call looks at the functions its bounds declare; when two bounds declare one name with different signatures, a call to it is error `call-method-ambiguous`. A function is called by its short form: a method on its receiver, as in `m.percent(25)`, and an associated function through its type, as in `Money.usd(200)`. Reaching a method through a type or interface path instead, as in `Money.percent(m, 25)` or `Ord.cmp(a, b)`, is error `call-method-receiver-missing`, and its safe fix writes the short form. No method hides another, so a path form is never needed.

**Constants.** `pub let max_retries: Int = 3`, at module level, or on a type as in `pub let Money.zero: Money = Money(cents: 0, currency: Usd)`. The initializer must be pure and is evaluated at compile time. A constant whose initializer can reach its own value, directly, through other constants or through the bodies of the functions it calls, is error type-constant-cycle-forbidden, reported once, at the constant that closes the cycle. The check is static: a read on a branch that evaluation would not take still counts, and a call through an interface bound reaches that method on every type that an `impl` line in the package names. An initializer that traps when it is evaluated is error type-constant-traps, reported at the initializer with the kind of trap. An initializer that does not finish within the compile-time evaluation budget is error type-constant-unfinished, reported at the initializer. The toolchain documents the budget; running out of it is not a trap. An initializer that can reach a foreign call, directly or through the bodies of the functions it calls, is error type-constant-foreign-forbidden, reported at the initializer: compile-time evaluation cannot call C.

**Recursion** is allowed. Tail calls are not guaranteed to be eliminated, so unbounded iteration uses loops.

**Attributes.** An attribute is a line that starts with `@`, written above a declaration. It tells the tools something about that declaration. It never changes what the program computes, and that is the test for what may be an attribute: a feature that changes meaning needs syntax of its own, as `requires` and `foreign` have.

| Attribute | Sits on | Arguments | Meaning |
| --- | --- | --- | --- |
| `@deprecated` | A function, a method or a type | An optional message string | Uses are errors, and the body of a function is its migration. See "Deprecation" below |
| `@noalloc` | A function or a method | None | The function must not allocate (section 10) |
| `@budget` | A bench, which must have one; a bench without one is error call-attribute-arguments-mismatch | One or more of `time:`, `allocs:`, `bytes:`, `copied:` | The limits the bench is checked against (section 12) |
| @notrap | A function or a method | None | The function cannot trap. See “No-trap contract” below |
| `@trusted_pure` | A `foreign fn` with no `Foreign` parameter and no foreign resource type in its signature | None | The author vouches that the C function only computes a result from its arguments. Nothing checks it (section 8) |

Five rules hold for every attribute:

1. The list is closed. Only the language defines attributes, and a program or a library cannot add one. An unknown name is error `name-attribute-unknown`, so a misspelling is caught.
2. An attribute sits only on the kinds of declaration the table names. Anywhere else is error `syntax-attribute-forbidden`. No attribute sits on a statement or an expression.
3. An argument is a constant: a literal, a name, or a call the compiler can evaluate, such as `time.ms(5)`. A wrong or missing argument is error `call-attribute-arguments-mismatch`.
4. Attributes come after the doc comment, one per line, in the order of the table. The formatter sets the order.
5. The names after `@` are not reserved words. `budget` and `deprecated` are ordinary names everywhere else.

The reason for one form is that each such feature used to cost a reserved word: `deprecated`, `noalloc` and `budget` were keywords, and `use`, `time`, `allocs`, `bytes` and `copied` were words with a meaning in one position. The user asked on 9 December 2026 that features of this kind stop adding keywords. A pragma inside a comment, as Go has, was rejected: a comment would then change what the tools do, and a misspelled one would be ignored without a word. `@name` is the form Java, Kotlin, Swift, Python and TypeScript share. The closed list follows Gleam.

The earlier spellings `deprecated use f`, a `noalloc` clause and `bench "..." budget(...)` are error `syntax-attribute-spelling-stale`, and the safe fix rewrites each one.

**No-trap contract.** A function marked `@notrap` cannot raise an `Assertion`, `Contract`, `Todo` or `Overflow` trap, in itself or in anything it calls. The compiler accepts it only when it contains no `assert` and no `todo`, every contract, refinement and overflow check in it is proved away by the interval rules, and every function it calls is marked `@notrap`. A call through a function value counts as able to trap. Anything else is error `contract-trap-forbidden`, reported at the operation that could trap. `OutOfMemory` and `StackOverflow` are outside the promise, as they are outside the `traps` line. Library functions that cannot trap are marked. The attribute is meant for the code that runs when something has already gone wrong: an abandon action, or the handling after `io.isolate`. Arithmetic on values of unknown size will rarely satisfy it, and that is accepted. It follows Rattle’s `#[never_panics]`.

**Deprecation.** A function or method is retired with `@deprecated`. Its body then says what a caller should write instead, and `agl fix` puts that body in place of each call.

```text
@deprecated
pub fn lookup(io: Io, source: Pricing, sku: Sku) -> Result<Money, Error> {
  price_of(io, source, sku, currency: Currency.Usd)
}
```

- The body is the migration. It is ordinary code that the compiler has checked, so it cannot name something that does not exist or fall out of date. A rename is a call to the new name. A new or reordered argument is a call that supplies it. A move is a call on the new receiver. The old and new functions need not have the same parameters. `@deprecated("...")` adds a message, and the message is the whole of the advice when no rewrite is possible.
- Any use of a deprecated function is error name-function-deprecated, in its own package or in one that depends on it. Test files are exempt, so a deprecated function or method stays tested until it is removed. The fix replaces the call with the body, puts each argument where its parameter stood, and adds any import the file lacks. Three conditions decide what is offered:
  1. A fix is offered when the body is a single expression or a single `return`, and names only items the caller can see. A body that uses `?`, or that returns from inside a nested expression, gets no fix: inlined, it would return from the caller.
  2. It is a safe fix when, in addition, every argument at the call is pure, or the body uses each parameter exactly once and in the order declared. Nothing is then evaluated twice, dropped or reordered. It is never safe when an argument at the call or a literal in the body takes its type from context, such as a numeric literal typed by the function's result, since inlined it could take another type.
  3. Otherwise it is a review fix. When the call's shape alone would make it safe, so that only a type taken from context stops it, the fix inlines in place as a safe fix would; otherwise it first binds the arguments with `let` in their written order.

  With no fix, the use is still an error and the diagnostic carries the message.
- `api.agli` shows the attribute, so a deprecation is visible in review before the function is removed. For a function whose body can be put in place of a call, it shows the body too, because a package that depends on the function needs the body to migrate. This is the one case in which a body is part of a public interface. A change to that body is a minor change.
- A type may carry `@deprecated("...")` with a message. Its uses are error name-type-deprecated, and there is no automatic fix: the language has no type aliases, so an old type and a new one cannot stand for each other. Variants and fields cannot be deprecated in 0.1.

```text
error[name-function-deprecated] pricing.lookup is deprecated
  quotes/quote:31:22
  fix 1    [safe]    replace with pricing.price_of(io, source, sku, currency: Currency.Usd)
```
