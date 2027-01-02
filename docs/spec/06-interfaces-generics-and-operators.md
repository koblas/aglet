# 6. Interfaces, generics and operators

!!! note "Draft 0.1, revision 1020, copied 2 January 2027"
    This page is a copy of the specification's text and is not edited here.
    The specification states the language; aglet does not build all of it
    yet. [Status](../status.md) lists what is built, and each page under
    [The language in brief](../language/index.md) has a "Not built yet"
    section where aglet is behind.

An interface is a named set of method signatures and laws. It constrains type parameters. An interface whose methods only read their receiver is also a type, whose values are made explicitly (“Interface values” below).

```text
pub interface Ord {
  fn cmp(self, other: Self) -> Ordering

  law antisymmetric(a: Self, b: Self) {
    a.cmp(b) == b.cmp(a).reverse()
  }

  law transitive(a: Self, b: Self, c: Self) {
    !(a.cmp(b) == Less && b.cmp(c) == Less) || a.cmp(c) == Less
  }
}

pub fn Version.cmp(self, other: Version) -> Ordering { ... }

impl Ord for Version
```

- Conformance is explicit, and it is one line with no body: `impl Interface for Type`. The line adds no code. It states that the type’s own methods meet the interface, and the compiler checks each one with the type put for `Self`. A missing method is error `type-impl-member-missing` and one with another signature is `type-impl-signature-mismatch`, both reported at the `impl`. A type whose methods happen to match does not have the interface until the line is written. One method may serve several interfaces.
- Coherence: one `impl` line per interface and type; a second is error `type-impl-duplicate`. The line must be in the module that defines the interface or the type (`type-impl-misplaced`). Put it with the type, which keeps imports pointing one way. The interface’s side is for a type from a lower layer whose methods already fit, because a module cannot add a method to a type it does not define. An `impl` on a refinement of an interface that its base type implements, built in or by an `impl`, is also a second implementation (`type-impl-duplicate`): a refinement is its base with a constraint, and there is no specialization. A newtype gives a type its own behaviour.
- A law is a block that yields `Bool`, with generated parameters. The test runner checks every law against every implementation (section 12). A law's parameters are generated and never passed, so the parameter rules of section 5 do not apply to them. A law block that compares values of type `Self` with `==` requires every implementing type to be `Data`: an `impl` for a type that is not is error type-data-not-satisfied (section 12). The laws the operator table states in prose are not `law` blocks: they put no bound on an implementing type, so `+` and `*` are open to any type, and `T: Add` does not imply `T: Data`. The test runner checks them only on implementing types that are `Data`. A generated draw on which such a law overflows is discarded, not counted as a failure.
- Methods of the operator interfaces must be pure.

**Visibility of a conforming method.** Where the interface and the type are both `pub`, each method the `impl` line relies on must be `pub` (`type-impl-member-private`, at the `impl`); the safe fix adds `pub`. Where either is private, a private method is enough.

**One name, two meanings.** A type has one method per name. When two interfaces ask for the same name and signature with different behaviour, one type cannot serve both, and the second goes on a newtype. The wrap is visible in the type, it is made once, and the wrapped value is passed on from there.

```text
// wire.Message and store.Record both declare fn encode(self) -> Bytes

pub fn Order.encode(self) -> Bytes {                  // what a client may see
  json.encode(Public(id: self.id, items: self.items))
}
impl wire.Message for Order

pub type StoredOrder = new Order

pub fn StoredOrder.encode(self) -> Bytes {            // everything, for the store
  binary.pack(self.value.id, self.value.items, self.value.cost)
}
impl store.Record for StoredOrder

wire.send(conn, order)?
store.put(db, StoredOrder(order))?
```

A newtype may also live in a third module, which then imports both the type and the interface and leaves the type’s own module free of the interface’s package.

**Why there is no `impl` block.** Earlier drafts put every method inside `impl T { }` or `impl I for T { }`. The user removed the blocks on 23 December 2026: they repeat the class wrapper of Java, they gather a type’s code into large blocks, and a method tied to one block cannot serve two interfaces. Go’s rule that a type has an interface when its methods fit was considered and the declaration was kept, as one line. The line tells the test runner which types to check an interface’s laws against, puts a missing-method error at the type and not at a distant call, and stops a type with a matching name from conforming by accident. The cost against Go is that a module imports each package whose interface it declares.

**Interface values.** `Handler(x)` makes a value of the type `Handler` from an `x` whose type implements that interface, so one list can hold values of different types.

```text
pub interface Handler {
  fn handle(self, path: String) -> Option<String>
}

fn site() -> List<Handler> {
  [Handler(Fixed(path: "/", body: "home")), Handler(Prefix("/docs"))]
}
```

The value is a record with one function value per method, each a closure that captures `x` and calls its method. What this section does not say follows from that record.

- **Which interfaces.** One that a package declares, with at least one method. Every method takes the receiver `self`, not `mut self` or `take self`, names `Self` nowhere else, and returns no second-class value. Any other interface written as a type, and any of the prelude or the standard library, is error `type-interface-value-forbidden`, which names the first method that is the reason.
- **Making one.** `Handler(x)` is the only way. There is no implicit conversion, and `Handler` is not a function value (`name-constructor-value-forbidden`). `x` is what a closure may capture: plain data or a handle. A resource is error `resource-storage-forbidden`, and a capability is `capability-storage-forbidden`.
- **Using one.** Only the interface’s methods can be called. No operation gives `x` back. The value is not `Data`: it has no `==` and no JSON codec, and it cannot be a message or the contents of a `Locked`.
- **Not an implementation.** An interface value does not implement its interface, so it does not meet the bound `T: Handler`, and an interface takes no `impl` line and no methods of its own. Laws run against each `impl`, as before.
- **Generic interfaces.** `Codec<Int>` is a type for each list of arguments, and `Codec(x)` takes its arguments from the `impl` of the type of `x`.
- **As an error.** `Result<Int, Handler>` is allowed. An interface is not a member of an error union, written or inferred (`type-union-member-invalid`).
- **Traps and allocation.** `traps` counts a call as able to run that method of every `impl` in the package, and the making of a value as reaching the methods of the type inside. A `@notrap` function may not make the call. A `@noalloc` function may neither make the call nor make a value.

**Generics.** Generics are bounded parametric polymorphism, not macros. A generic item is type-checked once, where it is defined, and then compiled once for each set of type arguments.

```text
pub type Pair<T> = { left: T, right: T }

pub fn Pair<T: Show>.show(self) -> String { f"({self.left}, {self.right})" }

impl<T: Show> Show for Pair<T>

pub fn largest<T: Ord>(items: List<T>) -> Option<T> {
  items.fold(None, fn(best, item) {
    match best {
      None => Some(item),
      Some(b) => if item > b { Some(item) } else { Some(b) },
    }
  })
}
```

- **What can be generic.** Types, functions, methods, interfaces and `impl` lines. Closures cannot.
- **Bounds.** `<T: Ord + Show>` names the interfaces `T` must implement. Inside the body, a `T` supports only what its bounds declare. With no bound it can only be copied, stored and passed on.
- **Checked at the definition.** A body that checks is valid for every type that meets the bounds. A use fails only on its type arguments: one does not meet a bound (type-bound-not-satisfied, or type-data-not-satisfied when the bound is `Data`, or type-json-not-satisfied when it is `Json`), is second-class or a resource where none is accepted (capability-storage-forbidden, resource-storage-forbidden), or the wrong number is written (type-argument-count-mismatch). No error comes from inside an instantiated body. Because each set of type arguments gets its own copy, the set of copies must be finite: a generic function that calls itself, directly or through other generic functions, with type arguments that grow on each round is error type-instantiation-unbounded, instantiation cycle, reported at the definition, at the call that closes the cycle. The same holds for a generic type whose fields, directly or through other types, use the type itself with type arguments that grow, as in `type P<T> = { a: Option<P<List<T>>>, d: T }`: type-instantiation-unbounded at its declaration, at the field that closes the cycle, whether or not the type is used. The copies count against the heap limit: a call that needs a copy past what the implementation can hold traps OutOfMemory when it is reached, and a program that never reaches such a call runs. A cycle that closes only through a call dispatched to an impl is type-instantiation-unbounded when the checker finds it within its search limits; past them, the copy limit is the backstop. The checker never reports type-instantiation-unbounded for a set of functions it could not finish judging.
- **`Data`.** The compiler implements the marker interface `Data` for every type whose values can hold no function, handle, resource or second-class value. The bound `T: Data` grants `==`, `!=`, `string.debug`, the JSON codecs and test generation. Nobody can implement `Data` by hand. The compiler also implements `Json`, which extends `Data`, for the `Data` types that have a JSON codec: those that contain no error union and no opaque type, except `time.Instant`, `time.Duration` and an opaque type declared in the module where the bound is checked. So only an opaque type's home module can encode or decode it, and no other module can forge one. A type argument that does not meet `Json` is error type-json-not-satisfied. Nobody can implement `Json` by hand either.
- **Type arguments.** They are inferred from the arguments and the expected type, and written out as `json.decode<Order>(text)` when neither decides (call-type-argument-missing). A type parameter of an `associated function`'s owner that a static call's signature does not mention, and that has no bound, is not a type argument of that call: nothing needs to decide it. One that has a bound is, and as nothing can decide it, the call is error call-type-argument-missing. A type argument may be any type except a second-class one (capability-storage-forbidden). A resource type is accepted (resource-storage-forbidden) by another resource type, and by a function whose signature uses the type parameter only inside resource types' arguments, where it is treated as a field (section 10), by testing.handle (section 8), and otherwise only by `Option` and `Result`, where it can only be matched or propagated with `?`.
- **Conditional implementations.** `impl<T: Show> Show for Pair<T>` applies only where the bound holds. A method states its condition on its owner’s parameters, as in `fn List<T: Ord>.max(self) -> Option<T>`, and exists only where the bound holds. A method that an `impl` line relies on must exist wherever that line’s bounds hold (`type-impl-member-missing`).
- **Generic interfaces.** An interface may take type parameters. A type implements a given interface at most once, whatever the arguments.
- **Compilation.** Code is monomorphized: one copy per distinct set of type arguments, with static dispatch and no boxing. A call on an interface value is the exception: it goes through a function value. No type information exists at run time.

The language has no macros, no reflection, and no compile-time execution beyond constant initializers. It also has no specialization, no value parameters such as array lengths, no default type arguments, no higher-kinded types and no associated types. The work that other languages give to derive macros is done by the compiler for every `Data` type (section 13).

| Operator | Built in for | User types through | Rule |
| --- | --- | --- | --- |
| `==` `!=` | Every type that implements Data | Not overridable | Structural |
| `<` `<=` `>` `>=` | `Int`, `Float`, `Char`, `String`, `Bytes` | `Ord` | Both operands have the same type |
| `+` | `Int`, `Float` | `Add`: `fn add(self, other: Self) -> Self` | Laws: commutative; associative except on `Float` |
| `-` | `Int`, `Float` | `Sub`: `fn sub(self, other: Self) -> Self` | Law: `a.add(b).sub(b) == a` when the type also implements `Add` |
| `*` | `Int`, `Float` | `Mul`: `fn mul(self, other: Self) -> Self` | Law: associative except on `Float` |
| `/` `%` | `Int`, `Float` | None | On `Int` the divisor's range must exclude zero (contract-divisor-zero). `/` truncates toward zero |
| Unary `-` | `Int`, `Float` | None |  |
| `&&` `\|\|` `!` | `Bool` | None | `&&` and `\|\|` short-circuit |

In this specificationle `Int` stands for every integer type and `Float` for both float types. Each has its own operators, and the two operands always have the same type.

Mixed-type arithmetic does not exist. `Instant + Duration` is written `instant.plus(duration)`, and `Money * Int` is `money.times(n)`. `String` has no `+`; use interpolation or `string.concat`.

`Show` is `fn show(self) -> String` and has no laws. `Int`, `Float`, `Bool`, `Char` and `String` implement it, and so do library types such as `time.Duration`. `f"{c}"` on a `Char` writes the character, not its code point. The collections `List`, `Map` and `Set`, and tuples, do not: `f"{xs}"` on one is type-bound-not-satisfied, and the fix is `f"{string.debug(xs)}"`.
