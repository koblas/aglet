<!-- Generated from the diagnostic registry by crates/agl-syntax/tests/docs_diagnostics.rs. Do not edit: run UPDATE_EXPECT=1 cargo test -p agl-syntax --test docs_diagnostics -->

# `type` diagnostics

The `type` area covers types, bounds, `impl`s, refinements and constants. It has 43 diagnostics. Each entry is the text `agl explain` prints. [Diagnostics](../diagnostics.md) explains names and areas.

## `type-main-signature-invalid` { #type-main-signature-invalid }

entry point has the wrong shape

The root module's `pub fn main` is the program's entry point, and the runtime calls it one way: `pub fn main(io: Io, args: List<String>) -> Result<(), E>`, where `E` implements `Show`. It takes no type parameters and no `self`; both parameters are positional, take no mode, and have exactly these types (their names are free); the result is a `Result` whose success type is `()`. Reported once, at the first part that differs.

**Example.** `pub fn main(io: Io) -> Result<(), String>`, which lacks `args`.

**Fix.** `pub fn main(io: Io, args: List<String>) -> Result<(), String>`. A module that is a library has no `pub fn main`.

**Look it up.** `agl explain type-main-signature-invalid`

## `type-bound-duplicate` { #type-bound-duplicate }

interface named twice in one type parameter's bounds

A type implements an interface once, so a type parameter's bounds name each interface once.

**Example.** `fn show_all<T: Show + Show>(xs: List<T>)`.

**Fix.** remove the repeated bound.

**Look it up.** `agl explain type-bound-duplicate`

## `type-union-member-duplicate` { #type-union-member-duplicate }

member repeated in a union type

A union type lists each member once. A member that counts as the base of another member (a refinement and its base) is a repeat too.

**Example.** `Int | String | Int`.

**Fix.** write each member once.

**Look it up.** `agl explain type-union-member-duplicate`

## `type-opaque-construction-forbidden` { #type-opaque-construction-forbidden }

value of a `pub opaque` type made outside its module

Only the module that declares a `pub opaque` type makes its values. Another module cannot turn a value into one, with a literal, a value that merely fits, or a join of branches, since that would skip the checks its own module makes.

**Example.** `let q: Quote = 5` where `Quote` is a `pub opaque` refinement of `Int` declared in another module.

**Fix.** make the value through a function the declaring module exports, such as its checked constructor.

**Look it up.** `agl explain type-opaque-construction-forbidden`

## `type-opaque-mutation-forbidden` { #type-opaque-mutation-forbidden }

value of a `pub opaque` type changed through `mut` outside its module

Only the module that declares a `pub opaque` type makes its values. Another module cannot pass such a value as a `mut` argument, or call a `mut self` method on it, since the callee could write any value of the base type into it.

**Example.** `bump(mut quote)` where `bump` takes `mut Int` and `Quote` is a `pub opaque` refinement of `Int` declared in another module.

**Fix.** change the value through a function the declaring module exports.

**Look it up.** `agl explain type-opaque-mutation-forbidden`

## `type-interface-mismatch` { #type-interface-mismatch }

bound or `impl` names something that is not an interface

A bound after a type parameter, and the first name of an `impl I for T` header, name an interface. A type, a variant or any other name there is not one.

**Example.** `fn show_all<T: Money>(xs: List<T>)` where `Money` is a type, or `impl Money for Quote`.

**Fix.** name an interface; to give a type a method of its own, write `fn Money.half(self)`.

**Look it up.** `agl explain type-interface-mismatch`

## `type-interface-value-forbidden` { #type-interface-value-forbidden }

interface that cannot be the type of a value

An interface of a package is the type of a value, made by `Handler(x)`, when it declares at least one function and each one takes the receiver `self`, names `Self` nowhere else, and returns no value that must stay in its scope. Any other interface only bounds a type parameter, and so does every interface of the prelude and the std. No `impl` is for an interface, and no method belongs to one from outside its declaration.

**Example.** `fn show_it(x: Show) -> String`, or `fn area_of(s: Shape) -> Int` where `Shape` declares `fn scale(mut self; by: Int)`.

**Fix.** take a type parameter bounded by the interface, `fn show_it<T: Show>(x: T) -> String`. If the interface is yours, move the function that stops it to an interface of its own.

**Look it up.** `agl explain type-interface-value-forbidden`

## `type-value-mismatch` { #type-value-mismatch }

value's type differs from the expected type

A value has one static type, and it must be the type its place expects: an annotation, a parameter, a field, a function's result, a `Bool` condition, a bound of a refinement. Nothing converts implicitly; a refinement and its base are interchangeable here (its range is contract-refinement-not-proved's), and `Never` fits anywhere. A `return` without a value in a function that returns one, an `if` used as a value with no `else`, and a conversion `Float(x)` applied to something that is not a number are mismatches of the same kind. So is a capability passed where a narrower one is expected, an `Fs` for an `FsRead`: the fix adds the call that narrows it.

**Example.** `let s: String = 1`, `takes("one")` where `takes(n: Int)`, `if n { … }` with `n: Int`.

**Fix.** convert by name (`x.to_float()`, `n.to_int()`), or change the annotation.

**Look it up.** `agl explain type-value-mismatch`

## `type-error-never-returned` { #type-error-never-returned }

declared error that the function never returns

A function that returns `Result<T, E>` returns each error type of `E` somewhere in its body: in an `Err(…)`, through a `?`, or as the result of a call. An error that never comes back makes each caller handle a failure that cannot happen. The rule judges whole types, not the variants of one. It does not hold for a method that an interface asks for, for `main`, for a type parameter, for a body with a `todo` or one that never returns, or in a test file.

**Example.** `fn area(s: Shape) -> Result<Int, ParseError> { Ok(s.w * s.h) }`.

**Fix.** take the error out of the result; when none is left, return the value itself, `fn area(s: Shape) -> Int`. Where a function value must return a `Result`, wrap the call: `fn(s) { Ok(area(s)) }`.

**Look it up.** `agl explain type-error-never-returned`

## `type-argument-count-mismatch` { #type-argument-count-mismatch }

wrong number of type arguments on a type

A generic type is written with exactly as many type arguments as it declares; a type that declares none takes none. The same holds for the arguments an `impl` or a bound gives its interface.

**Example.** `List<Int, String>`, `Map<String>`, or `Int<String>`.

**Fix.** give the type the number of arguments its declaration lists.

**Look it up.** `agl explain type-argument-count-mismatch`

## `type-operator-not-defined` { #type-operator-not-defined }

operator is not defined for the operand's type

An operator works on a type only when the type implements the interface the operator stands for (`Add` for `+`, `Ord` for `<`, `Eq` for `==`, and so on), and a unary `-` needs a numeric type. A refinement does not implement an operator's interface itself, only its base does. A type parameter needs a bound that gives the operator.

**Example.** `"a" - "b"`, `-flag` with `flag: Bool`, or `a < b` for a record with no `impl Ord`.

**Fix.** implement the interface for the type, add the bound to the type parameter (`T: Ord`), or use a type that has the operator.

**Look it up.** `agl explain type-operator-not-defined`

## `type-union-misplaced` { #type-union-misplaced }

union type used other than as `Result`'s error argument

A union `A | B` is a type only as the error argument of `Result`, where it is the set of errors a function can return. Anywhere else (a binding, a parameter, a field, a result) a union is not a type.

**Example.** `let v: Int | String = 1`, or `fn f() -> Int | String`.

**Fix.** declare a sum type with a variant for each member, or return a `Result` whose error set is the union.

**Look it up.** `agl explain type-union-misplaced`

## `type-union-member-invalid` { #type-union-member-invalid }

union member is not a declared type

Each member of a union is a type declared with `type`. A built-in or structural type, such as `Int`, a tuple or a `List`, cannot be a member, because a value would not say which member it belongs to. Neither can an interface, also where `?` or a branch adds one to an error set that is inferred.

**Example.** `Result<Int, Int | NotFound>`.

**Fix.** wrap the type in a declared type or in a variant of a sum type, and use that as the member.

**Look it up.** `agl explain type-union-member-invalid`

## `type-value-not-iterable` { #type-value-not-iterable }

`for` over a value that is not a collection

A `for` loop runs over a `List`, a `Set`, a `Seq` or a `Map`. A value of any other type is not walked by itself, but its type may have a method that walks it: `seq()` on each collection of `std.collections`, such as a `Deque` or a `Heap`, and `chars()` on a `String`, which gives each character as a `Char`. A number has none.

**Example.** `for x in q { … }` where `q: collections.Deque<Int>`, `for c in "text" { … }`, or `for x in 5 { … }`.

**Fix.** call the method that walks the value, `for x in q.seq() { … }`, which the safe fix does where the type has one. Otherwise loop over a collection or a range.

**Look it up.** `agl explain type-value-not-iterable`

## `type-range-bounds-mismatch` { #type-range-bounds-mismatch }

range bounds of two types

The two bounds of a range in a `for` header have one integer type, and the loop name has that type. A refinement is read at its base type, so a `Byte` bound and an `Int` bound agree. A literal bound takes the type of the other bound. The two bounds of a range pattern are both integers or both characters: `'a'..=122` is this error.

**Example.** `for i in a..<b { … }` with `a: UInt8` and `b: Int32`.

**Fix.** convert one bound to the other's type, as in `Int32(a)..<b`. The fix (review) does so when the narrower bound converts without loss; `Int` and `UInt64` have no such direction, so there is no fix for them.

**Look it up.** `agl explain type-range-bounds-mismatch`

## `type-literal-unrepresentable` { #type-literal-unrepresentable }

literal outside the range of its type

A number literal takes its type from context, and its value must fit that type. A `-` written directly on the literal counts; `0xFF` is 255 whatever the type. The bounds of a refinement are held to the same rule: each lies within its base type, and a bound too large for any integer type is rejected.

**Example.** `let b: Int8 = 128`, `let u: UInt8 = -1`, or `type Small = Int8 in 0..=200`.

**Fix.** use a wider type, or a value in range.

**Look it up.** `agl explain type-literal-unrepresentable`

## `type-refinement-range-empty` { #type-refinement-range-empty }

refinement range holds no value

A refinement's range must contain at least one value of its base. A range whose low end is past its high end, or whose open ends meet, leaves a type nothing can have.

**Example.** `type Never = Int in 5..=1`.

**Fix.** correct the bounds so that the range holds a value.

**Look it up.** `agl explain type-refinement-range-empty`

## `type-conversion-lossy` { #type-conversion-lossy }

conversion by type name that can lose information

`T(value)` converts a number to the type `T` only when every value of its type is also a value of `T`: a signed integer to a wider signed one, an unsigned integer to a wider unsigned one or a strictly wider signed one, `Float32` to `Float`, a `Char` to `Int`, `UInt32`, `Int32` or `UInt64` by its code point, and a literal to any numeric type it fits. It cannot fail. Nothing converts to `Char` this way: `Char.of(n)` returns an `Option<Char>`. Every other conversion is named, so the code says what happens to a value that does not fit.

**Example.** `Int8(n)` with `n: Int`, `UInt8(b)` with `b: Int8`, `Float(n)` with `n: Int`.

**Fix.** `Int8.of(n)` returns an `Option`, `None` when the value does not fit; `Int8.truncate(n)` keeps the low bits; `n.to_float()` gives the nearest float; `Float32.nearest(x)` narrows a float.

**Look it up.** `agl explain type-conversion-lossy`

## `type-annotation-missing` { #type-annotation-missing }

type of a binding or conversion source cannot be inferred

Types are inferred only inside a body, from the value and the expected type. When neither decides, as for `[]`, `None`, or `Ok(1)` with no error type, the binding needs an annotation. A conversion such as `Float(x)` needs to know the type of the value it converts.

**Example.** `let xs = []`.

**Fix.** `let xs: List<Int> = []`; for a conversion, annotate its source or give a type argument.

**Look it up.** `agl explain type-annotation-missing`

## `type-union-member-ambiguous` { #type-union-member-ambiguous }

union member a value belongs to cannot be inferred

A value that fits more than one member of a union, such as an integer literal bound where two members are number types, does not say which member it is. Neither the value nor a written type decides it, so it is not guessed.

**Example.** a value that fits two members of `A | B` bound with `let v = …` and no annotation.

**Fix.** write the member's type, as in `let v: A = …`.

**Look it up.** `agl explain type-union-member-ambiguous`

## `type-impl-member-missing` { #type-impl-member-missing }

type lacks a function that the interface of an `impl` declares

An `impl Interface for Type` says that the type has each function the interface declares, as a method or an associated function of its own. A type that lacks one would leave a call through the interface with nothing to run. A function that is there only under a bound the `impl` does not state, or only in a test file, is missing too.

**Example.** `impl Ord for Version` where no `fn Version.cmp` is declared, or `impl<T> Show for Pair<T>` beside `fn Pair<T: Show>.show(self)`.

**Fix.** add the function to the type, or the bound to the `impl`.

**Look it up.** `agl explain type-impl-member-missing`

## `type-impl-signature-mismatch` { #type-impl-signature-mismatch }

type's method does not match the signature the interface declares

The function that an `impl Interface for Type` relies on has the interface's signature: the same receiver and mode, the same parameters in number, side of `;`, mode and type (a label keeps its name; positional names are free), and the same result, with `Self` read as the type. A constant of the same name is not a function.

**Example.** `impl Ord for Version` beside `fn Version.cmp(self, other: Int) -> Ordering`, where `Ord` declares `other: Self`.

**Fix.** give the function the interface's signature, as the message shows it, or remove the `impl`.

**Look it up.** `agl explain type-impl-signature-mismatch`

## `type-json-impl-forbidden` { #type-json-impl-forbidden }

hand-written `impl Json` or `impl Data`

`Json` and `Data` cannot be implemented by hand: the compiler implements `Data` for every type whose values hold no function, handle or resource, and `Json` for every `Data` type with a JSON codec.

**Example.** `impl Json for Version`.

**Fix.** remove the `impl`; the compiler supplies it where the type allows.

**Look it up.** `agl explain type-json-impl-forbidden`

## `type-impl-member-private` { #type-impl-member-private }

`impl` relies on a method that is not `pub`

When an interface and a type are both `pub`, the methods that `impl Interface for Type` relies on are `pub` too: a caller that sees the type and the interface may call them. Where either is private, a private method is enough, but only in the module that defines the type.

**Example.** `impl Show for Money` beside `fn Money.show(self) -> String`, where `Money` is `pub`.

**Fix.** mark the method `pub`. The safe fix does so when the method is in the same file.

**Look it up.** `agl explain type-impl-member-private`

## `type-method-misplaced` { #type-method-misplaced }

method on a type of another module

A method, an associated function or a constant of a type, `fn Order.total(self)`, is declared in the module that defines the type. No other module adds to a type, and none adds to a type the language or the library defines.

**Example.** `fn Int.double(self) -> Int`, or `fn shapes.Square.area(self) -> Int` outside `app.shapes`.

**Fix.** write a plain function, `fn double(n: Int) -> Int`, or wrap the value in a newtype of your own.

**Look it up.** `agl explain type-method-misplaced`

## `type-method-duplicate` { #type-method-duplicate }

second item of one name on a type

A type has one method, associated function or constant of each name, in all the files of its module, whatever the bounds or the parameters. A refinement also has every method of its base, so it does not declare one of the same name, and it does not declare `of`, which every refinement has.

**Example.** two `fn Box.get`, or `fn Low.clamp(self)` where `type Low = Int in 0..=9`.

**Fix.** give one of them another name; for behaviour of its own, declare a newtype, as in `type Low = new Int`.

**Look it up.** `agl explain type-method-duplicate`

## `type-impl-misplaced` { #type-impl-misplaced }

`impl` outside the interface's or the type's module

An `impl Interface for Type` lives in the module that defines the interface or the one that defines the type (the type's head: `List<Money>` is `List`'s). An `impl` that covers every type must be in the interface's module.

**Example.** `impl Show for Int` in a package module.

**Fix.** move the `impl` to the interface's or the type's module, or define a type or an interface of your own.

**Look it up.** `agl explain type-impl-misplaced`

## `type-impl-duplicate` { #type-impl-duplicate }

second `impl` of one interface for one type

A type implements an interface at most once, whatever the interface's arguments, so a second `impl` that covers the same type, a blanket one included, is an error. A refinement is its base with a constraint: an `impl` for a refinement of a type that already implements the interface is a second implementation, and so is one for an operator the base lacks, since an operand is read at its base type.

**Example.** `impl Conv<Int> for Box` beside `impl Conv<String> for Box`, or `impl Add for Even` where `Even` refines `Int`.

**Fix.** remove the second `impl`; for behaviour of its own, declare a newtype, as in `type Even = new Int`.

**Look it up.** `agl explain type-impl-duplicate`

## `type-impl-parameter-unused` { #type-impl-parameter-unused }

`impl` type parameter that does not appear in the target type

Every type parameter of an `impl` appears in the type the `impl` is for. One that does not would implement the interface once for every type.

**Example.** `impl<T> Show for Box`.

**Fix.** remove the parameter, or use it in the target type.

**Look it up.** `agl explain type-impl-parameter-unused`

## `type-operator-not-pure` { #type-operator-not-pure }

operator method on a resource type

The methods of the operator interfaces, `Ord`, `Add`, `Sub` and `Mul`, must be pure, and a function is pure only when none of its parameters, the receiver included, is a resource. An `impl` of one of them for a resource type gives a method whose receiver is that resource, so it cannot be pure.

**Example.** `impl Add for Tally` where `Tally` is a `resource type`.

**Fix.** remove the `impl` and give the type a plain method instead, as in `fn Tally.plus(self, other: Tally) -> Tally`, called as `a.plus(b)`.

**Provisional.** The specification has not assigned this name; aglet did. See [Provisional names](../diagnostics.md#provisional-names).

**Look it up.** `agl explain type-operator-not-pure`

## `type-bound-not-satisfied` { #type-bound-not-satisfied }

type does not implement the interface

A type argument must implement every interface its bound names.

**Example.** `stroll(3)` where `fn stroll<T: Walk>(x: T)` and nothing implements `Walk` for `Int`.

**Fix.** write `impl Walk for T` where the type has the interface's methods, or pass a value of a type that implements it.

**Look it up.** `agl explain type-bound-not-satisfied`

## `type-data-not-satisfied` { #type-data-not-satisfied }

type is not `Data`

`==` and `!=`, and anything that needs `Data` (a `T: Data` bound, `string.debug`), take a type that implements `Data`. The compiler implements it for a type whose fields and payloads all do: not for a function type, a `Seq`, a resource, a task, a capability or a handle. A type parameter is `Data` only under the bound `T: Data`.

**Example.** `a == b` where `a: Holder` and `Holder = { run: fn(Int) -> Int }`.

**Fix.** compare the fields that are `Data`, or add the bound `T: Data`.

**Look it up.** `agl explain type-data-not-satisfied`

## `type-instantiation-unbounded` { #type-instantiation-unbounded }

generic function or type needs a copy for ever larger types

Each set of type arguments gets its own copy of a generic function or type, so the set of copies must be finite. A generic function that calls itself, directly or through other generic functions, with type arguments that grow on each round would need a copy for every size; the error is at the definition, at the call that closes the cycle. So would a generic type whose fields, directly or through other types, use the type itself with growing type arguments; the error is at its declaration, at the field that closes the cycle, whether or not the type is used.

**Example.** `fn nest<T: Show>(x: T; depth: Int) -> String` that calls `nest(Wrap(x), depth: depth - 1)`, or `type P<T> = { a: Option<P<List<T>>>, d: T }`.

**Fix.** keep the type arguments the same on each round, for example by recursing on a sum type such as `type Tree = | Leaf(v: Int) | Node(inner: Tree)`, or by turning the value into one fixed type (`x.show()`) before the call.

**Look it up.** `agl explain type-instantiation-unbounded`

## `type-tag-field-forbidden` { #type-tag-field-forbidden }

variant field named `tag`

`std.json` writes a sum as an object whose `"tag"` member names the variant, beside the variant's fields. A field named `tag` would collide with it, so no sum may have one, whether or not it is ever encoded. A record field named `tag` is fine.

**Example.** `type Event = | Click(tag: String)`.

**Fix.** rename the field, for example to `label`.

**Look it up.** `agl explain type-tag-field-forbidden`

## `type-json-not-satisfied` { #type-json-not-satisfied }

type has no JSON codec

`json.encode`, `json.decode` and `http.json` take a type that implements `Json`, and so does a `T: Json` bound. The compiler implements `Json` for every `Data` type except one that holds an error union or an opaque type of another module; `time.Instant` and `time.Duration` have codecs, and an opaque type has one in its own module. Nobody implements `Json` by hand. A type parameter is `Json` only under the bound `T: Json`.

**Example.** `json.encode(fetch())` where `fetch() -> Result<Int, NotFound | Denied>`.

**Fix.** convert the value to a type with a codec first, such as a sum that lists the errors, or add the bound `T: Json`.

**Look it up.** `agl explain type-json-not-satisfied`

## `type-refinement-cycle-forbidden` { #type-refinement-cycle-forbidden }

refinement base cycle

A refinement is its base with a constraint, so its chain of bases must end at a type that is not a refinement. Refinements whose bases lead back to one of them have no values to constrain. The error is reported once per cycle, at the base of the declaration that comes last in the package and closes it; no use of a type in the cycle is checked further.

**Example.** `type A = B in 0..=1` and `type B = A in 0..=1`, or `type Own = Own in 0..=1`.

**Fix.** give one of the refinements a base that is not a refinement, such as `Int`.

**Look it up.** `agl explain type-refinement-cycle-forbidden`

## `type-refinement-chain-excessive` { #type-refinement-chain-excessive }

refinement base chain deeper than 128 levels

A chain of refinement bases may be at most 128 levels deep. A refinement past that limit, or a use of a type whose chain goes past it, is reported at the base of the declaration over the limit.

**Example.** a refinement whose base is a refinement of a refinement, 129 levels down.

**Fix.** shorten the chain by giving a refinement in it a base that is not a refinement.

**Look it up.** `agl explain type-refinement-chain-excessive`

## `type-refinement-base-oversized` { #type-refinement-base-oversized }

refinement base larger than 1024 types

A refinement's base type, with each level's type arguments put in, may hold at most 1024 types, counting each occurrence. A base that grows past that, for example by nesting a generic refinement in its own argument, is reported at the base of the declaration.

**Example.** a generic refinement whose base repeats its type argument at every level, so that it grows past 1024 types.

**Fix.** use a smaller base, or name an intermediate type to cut the nesting.

**Look it up.** `agl explain type-refinement-base-oversized`

## `type-constant-cycle-forbidden` { #type-constant-cycle-forbidden }

constant needs its own value

A constant's initializer is evaluated at compile time, so it must not need the constant's own value, directly or through other constants.

**Example.** `let ping: Int = pong` and `let pong: Int = ping + 1`.

**Fix.** give one of the constants a value that does not depend on the others, or compute the value in a function.

**Look it up.** `agl explain type-constant-cycle-forbidden`

## `type-constant-traps` { #type-constant-traps }

constant initializer traps

A constant's initializer is evaluated at compile time. If evaluating it traps (an overflow, a failed `assert`, a `todo`, a false contract, or a resource limit), the constant has no value, and the program does not compile. The diagnostic names the kind of trap and, when it happens in a function the initializer calls, where.

**Example.** `let too_big: UInt8 = 200 + 100`.

**Fix.** give the constant a value that fits its type, or compute it in a function that returns a `Result` or an `Option`.

**Look it up.** `agl explain type-constant-traps`

## `type-constant-unfinished` { #type-constant-unfinished }

constant initializer does not finish

A constant's initializer is evaluated at compile time, within a budget of 100,000,000 evaluation steps: each expression evaluated, and each item a sequence yields, is one step. An initializer that has not finished when the budget runs out has no value, and the program does not compile. Running out of the budget is not a trap.

**Example.** `let spin: Int = forever()`, where `forever` loops with `for {}` and never breaks.

**Fix.** make the computation end, or compute the value at run time in a function.

**Look it up.** `agl explain type-constant-unfinished`

## `type-constant-foreign-forbidden` { #type-constant-foreign-forbidden }

constant initializer calls foreign code

A constant's initializer is evaluated at compile time, where no foreign code runs, so it must not reach a `foreign fn`, directly or through the bodies of the functions it calls. The check is static: a call on a branch evaluation would not take counts, and so does a call through an interface bound. A call through a function value is reported when evaluation meets it.

**Example.** `let limit: Int = bound(3)`, where `@trusted_pure` sits above `foreign fn bound(size: Int) -> Int = "ZSTD_compressBound"`.

**Fix.** compute the value in a function and call it at run time, or write the constant's value out.

**Look it up.** `agl explain type-constant-foreign-forbidden`

## `type-sql-statement-invalid` { #type-sql-statement-invalid }

SQL statement is not a plain literal

A SQL statement has type `sql.Statement`, and only a plain string literal (one line or a `"""` block) becomes one, from context. An `f` literal or any other `String` would let values into the SQL text, which is how injection happens.

**Example.** `run(f"select * from users where id = {id}")`, or `run(query)` with `query: String`.

**Fix.** write the SQL in place as a plain literal and pass the values as parameters; to name a statement, annotate it: `let q: sql.Statement = "select 1"`.

**Look it up.** `agl explain type-sql-statement-invalid`
