# aglet

The bootstrap compiler for **AGL** (working name), a language designed for
agent-authored code. The design lives in the
[design brief and language specification](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76).
Its "Language specification" tab (DOC-SPEC) is normative.

User documentation: <https://koblas.github.io/aglet/> (source in `mkdocs.yml` and
`docs/`; build with `docs`, preview with `docs-serve`).

## Status

| Area (DOC-SPEC 15 build order) | State |
| --- | --- |
| Lexer (section 1) | Done, at DOC-SPEC rev 208: string forms `"…"`, `f"…"` and `"""` blocks; no duration literals (design 004). Conformance cases in `conformance/lex` |
| Parser (DOC-SPEC 2) | Done at rev 208 (`agl parse`, `agl check`), including `guard let`, `deprecated use` and the `()` pattern (design 005); at rev 400, `defer` (with E0505), `select` and `requires` on resource types, parsed and formatted (design 039; checked by design 043, and `select` by design 042: E0620, E0622, E0623, arm types and `Result<T, Cancelled>`); at rev 451, loop labels and `for {}` with E0062, E0063 and E0044, `while true` rewritten by `agl fmt`, and labelled jumps run by `agl test` (design 049). Cases in `conformance/parse`, spec examples in `conformance/spec-examples`, 50 ported Go/Rust by Example programs in `conformance/examples` |
| Formatter (DOC-SPEC 14) | Done (`agl fmt`; E0010 from `agl check`). Cases in `conformance/fmt`; spec-example layout gaps in `conformance/spec-examples/fmt-defects.json` |
| Names (DOC-SPEC 3, 5, 7) | Modules, imports and local names (design 006), items and visibility (design 007) done: `agl check <package>` reports E0150–E0171, E0196–E0199 and the name-based foreign idioms, and knows the std modules' contents. Types of expressions (design 008, slice 008a) done: E0200, E0201, E0210, E0310, E0311, E0320, E0330, E0331, E0400. Patterns (design 009, slice 008b) done: E0109 with its `guard let` fix, E0111, and constructor sub-patterns read as field patterns (E0200). Members (design 010, slice 008c) done: member lookup through inherent and `impl I for T` methods, E0199 and E0197 on members, E0220, the method idioms E0028 and E0040. Cases in `conformance/check`. `mut self` receivers (design 011, slice 008e) done: E0400 on a `mut self` call whose receiver cannot change, and on temporaries. Deprecated method calls (design 012, slice 008f) done: E0170 on method calls with a safe rename; `deprecated use` in `impl I for T` is E0171. Types used as values (design 013, slice 008d) done: E0199 for a sum, refinement, interface or type parameter used as a value, `R.of` typed, E0197 for `.of` on a `pub opaque` refinement. SQL statements (design 014, slice 008g) done: `sql.Statement`, plain literals typed from context, E0910. Interface-path calls (design 015, slice 008h) done: `I.m(a)` typed, E0199 with a fix to `a.m(…)` or `R.f(…)` for a second spelling, E0240, E0210, and MB-9's E0220 for clashing associated functions. Ruled follow-ups (design 016, slice 008i) done: E0109 on `for` and lambda tuple patterns and its `let p = e?` fix, E0232 (`pub` in `impl I for T`), E0502 (`take self` on a type holding no resource), `agl fmt` writing `total: total` as `total`, an interface path past an inherent method (IP-3), and E0197 on a literal at another module's `pub opaque` refinement (VA-8). Generics, interfaces and unions (designs 017–019, slice 009) done: impl conformance and coherence (E0230, E0231), bounds checked at uses and in written types (E0240, E0250), operators through `Ord`, `Add`, `Sub`, `Mul`, `mut self` through a bound (E0400), type-argument counts, bare unions only as `Result`'s error argument, union methods (E0351), `find_cause` (E0350) and `main`'s error `Show`. Bounds with type arguments (design 020, slice GN-1) done: `T: Into<String>` parsed and formatted, its arguments checked as written types (E0200, E0240, E0250, E0196 for an interface named twice) and matched exactly against impls and bounds at every use; `x.into()` reads the bound's arguments. A union method whose signature differs by member's arguments is E0351 (GN-28), and `T: Self` is E0199 (GN-29). Function results (design 021, DOC-SPEC rev 271): a body with statements returns with `return`; a final value there is E0330 with a safe `return` fix, and `agl fmt` writes a lone `{ return x }` body as `{ x }`. Tests as functions (design 022, DOC-SPEC rev 274): `fn test_name(t: Test)` (named `test_` since design 051, rev 451: E0802 for a `test_` function of another shape or a use of a test, E0803 for a helper that nothing calls) in `src/**/<name>_test.agl` files, the `Test` API typed, E0043 for foreign test forms, E0800, E0801, E0820, E0821, and test files exempt from E0170. Spec files (design 023, rev 284): `agl check` loads `spec/`, each directory a test module of its own (`app.spec`) that sees only the `pub` items it imports, and `t.system()` in `*.integration.agl`; running tests waits for the interpreter. Imports and packages (design 024, rev 286): `import p as q` with `as` reserved, one-token qualifiers (E0155), dependency handles checked (E0157) and listed by E0198, aliases only at a clash (E0158) and one per module (E0159); `agl lock` and E0920–E0922 wait for dependency loading (#62). Flow checks, part A (design 025, rev 288): match exhaustiveness and unreachable arms by usefulness (E0107 with a fix adding `todo` arms, E0108), `while let` patterns (E0110) and guard `else` blocks that fall through (E0112). Part B: overlapping `mut` arguments (E0410, through nested arguments too since design 029, and beside any use of a variable another argument, operand or element changes since design 030), captures that change or hold a resource or capability (E0420, E0421, E0441) and second-class storage (E0440). Part C: linearity, a resource left held on a path (E0500, a `_` dropping one too) and a use after it was given away (E0501), std resources and tasks included (design 036). Resource rules (design 043, rev 423): a resource releases itself, and E0500 holds only a value that holds a `requires` type; E0504 checks the `requires` names, and E0506 a resource type that holds such a value without declaring `requires`; a lent task joined or cancelled is E0503; `defer` counts as finishing, its calls walked at each normal exit; a literal written as the argument of `group`, `within`, `shielded` or `spawn` may use a surrounding resource (E0421 otherwise); an owned `let` resource may call `mut self`. Constants (design 029, rev 299; design 035, rev 317): a constant whose initializer can reach its own value, through other constants or through the bodies of the functions it calls, is E0260; `agl check` evaluates every initializer of a clean package: a trap is E0261, and one that does not finish within the compile-time budget of 100,000,000 steps is E0262. Instantiation cycles (design 034, rev 317): a generic function whose calls grow its type arguments round a cycle is E0251, and so is a generic type whose fields grow its own (rev 466, #256). Ruled follow-ups (design 033, rev 313): an `impl` on a refinement of an interface its base implements is E0231, a constructor of two or more fields used as a value is E0199 with a lambda fix, and a `break` or `continue` outside a loop, or in a lambda inside one, is the parser's E0061. Lossless conversions (design 050, rev 451): `T(value)` for every lossless pair of numeric types and for literals, E0202 for the rest, a refinement judged by its range, and E0010 for a conversion to the value's own type or of a literal, which `agl fmt` removes (or moves onto the binding) inside a package; the interpreter runs them. Design 055 (rev 466) adds E0610 and E0611 for a handle or a function in a `Locked` or a message, E0624 for an impure `select` guard, E0502 on every `take` of a value that is not a resource, and E0197 on any base-typed value, a `mut` argument included, at another module's `pub opaque` refinement. Interval proofs (design 058, rev 472): E0700 proves each value accepted at a refined type, a `mut` write-back included, by DOC-SPEC 12's interval arithmetic and narrowing (`if`, `&&`, `||`, `!`, a `Never` guard, `match` patterns), and E0710 rejects an integer divisor that may be zero. Design 059 (rev 475) makes an `if`, `match` or list with no expected type the join of its values along the refinement chain (an opaque refinement's base value in it is E0197 in either order, two sibling opaque refinements join to their base, a mismatched one is `Unknown`), reads an operator's operand at the base type, gives a literal list or tuple its expected refined type, closes a refinement's type path, and adds E0197 for a `mut self` method on an opaque refinement. Design 061 (rev 478) drops a refinement's `Add`, `Sub` and `Mul`, so generic arithmetic computes at the base (E0240 at a written refinement), and every other interface whose member hands back or writes back `Self` (E0240 at the call), and joins a generic call's arguments as a list's elements are |
| `agl api` (DOC-SPEC 3, 14; build step 8) | Done (design 026, rev 297): `agl api` writes `api.agli` per `src/` module (every `pub` item without its body, laid out by the formatter, with its `///` lines, `deprecated use` and the derived `reaches`, `traps` and `foreign` lines); `--check` reports stale, missing and orphan files as E0930; `--diff <rev>` labels the change patch, minor or major. Traps over-approximate through a reach graph from the type pass. Cases in `conformance/api`. `agl query` and the test cache wait for later slices |
| Pure std signatures (DOC-SPEC 13) | Done (design 027, rev 297): the methods and associated functions of every number type, `String`, `Bytes`, `List`, `Map`, `Set`, `Option`, `Result` and `Seq`, and `std.string`'s functions, read from interface text in `crates/agl-check/std/*.agli`, so std calls are typed: E0200, E0400, E0410, E0330, E0240, E0250, E0199 and E0910 fire at them. `std.math`, `std.bytes` and `std.list` are listed and closed (design 029, rev 299; `std.math`'s pairs labeled, design 030, rev 300), their runtime with #94. Closing the std model (design 057, rev 466): the primitives and listed prelude types are closed (E0199 for an unlisted member, `Receiver`'s included), written std type arguments meet their bounds (E0240, a `Map` key and a `Set` element `Ord`), `T.min_value`/`T.max_value` are typed and run, every integer type has `abs`, `min`, `max` and `clamp`, and `Ordering.reverse` runs (rev 471) |
| I/O std signatures (DOC-SPEC 8, 11, 13) | Done (design 036, rev 317): `std.time`, `std.json`, `std.task`, `std.testing`, `std.env`, `std.fs`, `std.net`, `std.http`, `std.proc`, `std.rand` and `std.c`, the capabilities' methods and accessors (`io.fs`, `io.clock`, …), `Task`, the handles and the std resources are typed from `crates/agl-check/std/*.agli`. E0330, E0320, E0440, E0441, E0420, E0422, E0500, E0501, E0503 and E0910 fire through them; `Duration` and `Instant` have their listed impls. Streams (design 041, rev 405): `std.stream`'s readers, writers and the interfaces `Source` and `Sink`; `Fs.open` and `create` give a reader and a writer, `Conn` splits into them, and no resource method takes a capability; `Sender` and `Receiver` are prelude types, `join` gives `T`, and `agl api`'s `reaches` lists resource types. Std type bodies (fields, constructors, patterns) wait for #149. They run in `agl test` as designs 037, 038 and 044 say (design 044: readers, writers, `stream.memory`, `Fs.open`/`create`, package sources and sinks, `defer` and abandon; design 045: groups, tasks, `join`/`cancel`, channels, `Clock.after`, `locked`, `each`, `shielded`, the seeded scheduler and its deadlock report; design 046: `select`, `Group.lines` and `chunks`; design 047: `testing.host`, `http.get`, `send`, `text` and `json`, `Net.only` and `Net.connect`'s errors; design 048: `Net.listen`, `Listener.accept`, loopback `Net.connect`, `Conn.split` and `reader` over in-memory pipes, `net.serve` and `http.serve`, and the release walk), except streaming HTTP (#217), `testing.stand_in` (#160), `std.sql` and `std.c`, which `agl test` reports as not built |
| Interpreter, `agl test` | Core: pure functions over scalars, records, sums, `match`, loops, `?` and `mut`; `agl test [filter]` with `t.equal`, `t.not_equal`, `t.check`, `t.fail` (design 028). Std runtime (design 031): every method of the number types, `String`, `Bytes`, `List`, `Map`, `Set`, `Option` and `Result`, the functions of `std.string`, `std.math`, `std.bytes` and `std.list`, `f` literals through `Show`, `?`, `==` on every Data type and built-in `Ord` for sorting; strings and bytes slice as views. Closures, constructors and std functions as values, and every `Seq` builder, adapter and consumer, lazy, with `for` over a `Seq` (design 032). Interface dispatch (design 034): generic functions and methods run once per set of type arguments, calls through bounds, `I.m(…)`, `T.f()`, operators and `Show` choose their impl when lowered, `Ord` in sorting and in `Map`, `Set` and `Seq` members, methods on error unions, `is` patterns and `find_cause`. Traps and limits (design 035): `Overflow`, `Todo`, `Assertion`, `Contract` from `requires` and `ensures` checked at run time, `StackOverflow` at 50,000 calls or when nesting fills the interpreter's stack, `OutOfMemory` past a 512 MiB heap, each ending only its test; `agl test --json`; smaller limits per package through `[bootstrap.limits]`. Simulated io (design 037): each test's `t.io` is a fresh world with an in-memory `Fs` (its readers and writers wait for #175), a virtual clock and `std.time`, console, env, a seeded `Rand`, log lines and `Proc`, scripted through `std.testing`; `std.rand` (design 040, rev 400): `rand.Seeded`, pure SplitMix64, exact and repeatable, and the second-class `rand.Secure`, drawing from the test's `Rand`, which keeps only `bytes`; `io.within`, `io.isolate` and `io.checkpoint` with deadlines and cancellation. JSON (design 038): `json.parse`, `json.encode<T>`, `json.decode<T>` and `http.json` through a codec lowered per concrete type, and the checker's `Json` bound with E0252 and E0253 (DOC-SPEC rev 360). Refinement checks: design 052's run-time stop is gone since E0700 proves refinements at check time (design 058). `f(mut x)` runs through a function value. `agl test --integration` adds the integration tests, but `t.system()` waits for step 5. Return traces and seeds (design 054): every `Err` carries a return trace, printed under a test that returned `Err` (and as `return_trace` with `--json`); `agl test --seed n` seeds each test's world, and `--explore n` reruns each test under `n` further seeds and names the one that failed. Design 062 starts each task's thread straight from the test's thread scope, and makes the release walk visit only live resources and a pipe read without copying its tail, so a loop of many connections stays linear |

## Setup

The environment comes from [devenv](https://devenv.sh), with Rust pinned in `devenv.nix`.

```bash
direnv allow
```

Or, without direnv:

```bash
devenv shell
```

## Commands

```bash
cargo test --workspace
```

```bash
devenv test
```

`devenv test` runs fmt, clippy and the tests, as CI should.

```bash
agl lex path/to/file.agl
```

```bash
agl check src --json
```

```bash
agl fmt src
```

```bash
agl explain E0005
```

To regenerate the conformance expectations after an intended change, run the
command below, then review the diff before committing:

```bash
UPDATE_EXPECT=1 cargo test -p agl-syntax --test conformance --test conformance_parse --test conformance_fmt
```

## Layout

```
crates/agl-syntax   lexer, parser, syntax tree, formatter (src/fmt)
crates/agl          the `agl` binary
conformance/        the conformance suite (DOC-SPEC 15): lex, parse, fmt, spec-examples
conformance/examples  ports of Go by Example and Rust by Example, each citing its origin
docs/decisions.md   choices where the spec is silent; candidates for DOC-SPEC 16
docs/design/        one design note per slice
```
