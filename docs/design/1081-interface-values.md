# 1081: interface-typed values, limited form

**Implements:** DOC-SPEC 0, 6 and 15 as changed at rev 938 (gate G3, step 3); before, they said an interface is not a type. **Pitfalls:** IMP-23. **Status:** built

## Scope

An interface may be written as a type. That makes a list of handlers, a plugin type from another package, and a user-written test double possible.

```
interface Handler { fn handle(self, path: String) -> Option<String> }

fn site() -> List<Handler> {
  [Handler(Fixed(path: "/", body: "home")), Handler(Prefix("/docs"))]
}
```

**One rule defines the feature.** `Handler(x)` is a record with one function value per method of `Handler`, each written as a lambda that captures `x` and calls its method: `fn(path) { x.handle(path) }`. `h.handle(p)` calls that function value. Whatever this note does not say follows from that record: what `x` may be, what the value may be put in, copies, release, crossing tasks.

Left out, each an error today and free to add later: `mut self` and `take self` methods; interfaces of std and the prelude; an interface value as the argument of a `T: Handler`; implicit conversion; any way back to the type inside (no cast, INV-11).

## Design

**Types.** `Ty::Named(Def::Pkg { iface }, args)` stands for the type; `lower_at` and `owner_scope` stop turning a usable interface into `Ty::Unknown`. `Env::iface_value(&Def) -> Result<(), Unusable>` decides, once per interface, whether it is usable: it belongs to a package, has a method, each function in it has the receiver `self` and names `Self` nowhere else, and none returns a second-class value (`Log`, `Task<T>`), which a function value may not return. An unusable one stays `Ty::Unknown`, so nothing cascades.

**Properties.** `Env::iface_fields(t)` gives the methods as `Ty::Fn`, arguments substituted. `holds` and the other declared-type walkers read an interface as a type with those fields. So it is not `Data` or `Json`, has no `==`, is no message or `Locked` contents, is no resource, and `find_cause` rejects it. IMP-23 holds: structure decides. The type-growth graph of `inst_cycle` walks the fields too: `interface P<T> { fn next(self) -> Option<P<List<T>>> }` is `type-instantiation-unbounded` at its declaration.

**Making one.** `Handler(x)` is typed beside `ctor_value`: one positional argument of type `T`, result `Handler<args>`. `T` must implement the interface; the interface's own arguments come from that `impl` (a type implements an interface once), or from the bound when `T` is a parameter. An error union implements it when every member does with the same arguments; members whose arguments differ leave no one type, so that is `type-bound-not-satisfied` naming the first member that differs (GN-28). `T` must be what a closure may capture: plain data or a handle. Facts: `iface_makes: node -> (iface type, T)`.

**Calling one.** `h.m(a)` on an interface type is typed by `bound_sig`, so labels, modes and defaults of messages are those of a call through a bound. Fact: `iface_calls: node -> (iface, member)`. `h.m` without a call is `name-method-value-forbidden`, as for any method.

**Lowering.** `collect` pushes `Shape::Record(method names)` for each usable interface, with `field_tys` of `ValTy::Fn`. `Handler(x)` lowers to a block that binds `x`, then the record of one `ir::Lambda` and `LambdaTypes` per method, each body `run(mono::resolve(iface, m, T), …)`. A call lowers to `Expr::CallValue` of the field. The interpreter and the runtime need no change; the backend now compiles the lambdas of a module constant (IF-11).

**Reach, making.** `Handler(x)` reaches each method of the interface at `T`, as the lambdas in the record would: through the `impl` when `T` is known, per instance when it is a parameter. It counts in `traps` and the constant-cycle rule, and as a function value handed on when it goes to a dependency. So a function that only makes a value shows the traps of its methods.

**Reach, calling.** A call is `Reach::Method { iface, member }`, as a call through an interface path is: it reaches that method of every `impl` in the package, so `traps` and the constant-cycle rule over-approximate as API-6 and TL-6 say. `query callers` reads it as a call through a bound, of the interface's method alone (QD-6). In a package with dependencies it may also run a dependency's code, as a call through a bound may, and adds the same trap kinds. `@notrap` counts it as able to trap, and `@noalloc` counts `Handler(x)` as an allocation and the call as able to allocate, as for a function value. Making needs each method's instance at `T`, so `inst_cycle` has those edges too: `Handler(Box(self))` inside `Box<T>.handle` is `type-instantiation-unbounded`.

**Invariants.** INV-1, INV-2: a method that does I/O still takes its capability as a parameter, and no capability or task can be captured. INV-3: purity is read from the signature as before. INV-5, INV-6: read-only methods on an immutable copy; a value can hold only values made before it. INV-8: one spelling. D-02's "no hidden dispatch": the type at the parameter and `Handler(…)` at the making both show it.

## Errors and recovery

| Input | Code | At |
| --- | --- | --- |
| An unusable interface written as a type or called as a constructor; the message names the first method that is the reason, or says the interface belongs to std or the prelude | `type-interface-value-forbidden` | the type or name |
| `Handler(x)`, `x` does not implement it | `type-bound-not-satisfied` | the argument |
| `Handler(h)`, or `h` for `T: Handler`: an interface value does not implement its interface | `type-bound-not-satisfied` | the argument |
| `x` is a resource, or second-class | `resource-storage-forbidden`, `capability-storage-forbidden` | the argument |
| `x` of a type parameter that may be a resource | `closure-resource-capture-forbidden`, as capturing it gives | the argument |
| An interface as a member of an error union, or in `e is Handler` | `type-union-member-invalid` | the member |
| `x` where a `Handler` is expected | the mismatch code of that place, its message adding "write `Handler(x)`" | as today |
| Not exactly one positional argument | `call-arguments-mismatch` | as for a constructor |
| `Handler` as a function value | `name-constructor-value-forbidden`, message with the lambda | the name |
| `Handler(x)` as a pattern | `name-type-unknown`, its text corrected: an interface value has no pattern | the name |
| `impl I for Handler`, `fn Handler.f(self)` | `type-interface-value-forbidden`, as today; the messages and `agl explain` no longer say that an interface is not a type | as today |
| A private interface in a `pub` signature | `name-private-type-exposed` | as today |

No new code. A `Handler(x)` with an error has type `Handler`, so its uses stay quiet.

## Spec gaps

| Id | Question | Choice |
| --- | --- | --- |
| IF-1 | Which interfaces are types? | A package's own or a dependency's, with at least one method, every one with the receiver `self`, no other `Self`, and no second-class result. A `take` or `mut` parameter and a resource result are fine. Revises IM-8 and VA-1 |
| IF-2 | How is a value made? | `Handler(x)` only. An implicit conversion would be a second spelling (INV-8) and would hide the dispatch (D-02) |
| IF-9 | Is `Handler` a function value, as other one-field constructors are (CL-2)? | No, `xs.map(Handler)` is rejected: nothing would say which type goes in. A lambda says it |
| IF-10 | May an interface be an error, `Result<Int, Handler>`? | Alone, yes. As a member of a union, no: members are types declared with `type`, and `is` would be a type test |
| IF-3 | Does an interface value implement its interface? | No. `List<Handler>` and `T: Handler` are two ways to take a handler, and the signature says which. Can be added without breaking a program |
| IF-4 | What may be inside? | What a closure may capture: plain data and handles. A generic `T` as a closure captures it |
| IF-5 | `Data`, `Json`, `==`, messages, `Locked` | None of them, as for a record that holds a function value |
| IF-6 | Laws | They run against each `impl`, as before; an interface value is no implementation |
| IF-7 | `traps`, `callers`, `@notrap`, `@noalloc` | Above, under Reach |
| IF-8 | A generic interface, `Codec<Int>` | A type for each argument list; `Codec(x)` takes its arguments from the `impl` |

## Conformance plan

`run` cases run in the interpreter and as a native build with the same output.

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0194-interface-value-types` | accepts | the type as parameter, result, field, `List`, `Map` value, `Option`, function type, `var`; made from a record, a sum, a newtype, a refinement, a primitive, a type parameter, an error union; IF-8 |
| `run/0136-interface-value-handlers` | accepts | the list of handlers; two or more methods; labels; a method that takes `Io`; a `mut` parameter; an interface whose method returns its own type; a value held in a type its own method reads; a `take` parameter; a module constant; a `Sender` inside, whose channel closes when the value's last binding ends |
| `run/0137-interface-value-generic` | accepts | IF-8, conditional `impl`, `T: Handler` inside a generic function |
| `run/0138-interface-value-tasks` | accepts | captured by two tasks; a `Locked` handle inside |
| `test/0107-interface-value-double` | accepts | a user-written test double, returning canned replies and recording calls in a `Locked`; laws still run |
| `agl-run/0400-interface-value-plugin` | accepts | the interface in one package, two implementations in others |
| `check/1690-interface-value-unusable` | rejects | IF-1: `mut self`, `take self`, `Self` in a parameter and in a result, an associated function, no method, std, prelude; one report each |
| `check/1691-interface-value-made-wrong` | rejects | IF-2, IF-3, IF-4: no `impl`, no conversion, a value in a value, a resource, a capability, a parameter that may be a resource, a union with differing arguments, a union member, argument count, the name as a value, as a pattern |
| `check/1692-interface-value-not-data` | rejects | IF-5 |
| `check/1693-interface-value-limits` | rejects | IF-7, the instantiation cycle, growing interface types, and a constant that reaches itself through a value it makes |
| `api/0048-interface-value-items`, `api/0049-interface-value-dependency`, `query/0064-callers-interface-value` | accepts | `api.agli` text, the `traps` line of a caller, of a function that only makes a value, and with the interface in a dependency; `query callers` through an interface value |
| `check/1087`, `check/1098`, `check/1606` | changed | `Named`, a usable interface, is now a type; the std ones stay rejected |

## Seen, not filed

- Two functions of one name in an interface are accepted, and the first signature counts.
- An interface and a variant of one name: `name-item-duplicate` is followed by two reports at uses of the name.
- `query callers A.f` leaves out a value made from an error union `A | B`.
- `f"{hs}"` with `hs: List<Handler>` advises `string.debug(hs)`, which is rejected too.
- An inferred error set takes a `String` beside another member with no report.
- `h.next()` where `next` is a function-typed field reports `name-member-unknown` three times when its result is used in a `for` body: `for h in hs { let a = h.next() match a.f() { … } }`.

## Review

- spec-reviewer (design, 551066d4): fix-then-ship. 6 MAJOR and 2 MINOR, all taken into the note: reach of making a value, second-class results, growing types, unions with differing arguments, union members, missing cases, message texts, superseded decisions.
- spec-reviewer (review, 89544d5b): fix-then-ship. 2 MAJOR in the slice (interface in an inferred error set, no capability case) and 2 MINOR fixed in the fix pass; 1 older defect filed (#1084).
- rust-reviewer (review, 89544d5b): fix-then-ship. 1 BLOCKER (`Handler([])` accepted, then not run), 1 MAJOR and 1 MINOR fixed in the fix pass.
