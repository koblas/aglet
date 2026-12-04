# 031: The interpreter's std runtime

**Implements:** DOC-SPEC (rev 303) 13 ("Numbers and text", "Collections", the `std.string`,
`std.math`, `std.bytes` and `std.list` listings, "Compiler-provided operations", "Text formats"),
1 (`f` literals), 4 and 6 (`==` on Data, `<` on `Bytes`), 7 (order, `?`, `for`), 10 and 15
("Copies", "Interpreter"). Builds on 027, 029 and 030 (std signatures) and 028 (the core).
**Pitfalls:** INV-5, INV-6, IMP-7, IMP-28. **Issues:** #94. **Status:** built

## Scope

| In | Out (owner) |
| --- | --- |
| Every method and associated function of `Int` (each width), `Float`, `Float32`, `String`, `Bytes`, `List`, `Map`, `Set`, `Option`, `Result` in `std/prelude.agli`, and every function and constant of `std/{string,math,bytes,list}.agli` | `Seq` and every `seq()` (#95) |
| Higher-order natives (`map`, `filter`, `fold`, `sort_by`, …) over named functions; calling a function-typed local | Closures, a constructor or std function used as a value (#95) |
| `f` literals: built-in `Show` (`Int`, `Float`, `Bool`, `String`, `()`, and a refinement through its base), a package type's `impl Show` called statically; `assert` with an `f` message | `Show` through a bound `T: Show` or of an error union (#95); `Cancelled` and `Trap` (step 5, #96); `Option`/`Result`, which have no `Show` (checker defect, SR-14); `List`, `Map`, `Set`, tuples (ruling, SR-14) |
| `.of` on refinements (§13 "Compiler-provided operations", §12): an `Int` or `Float` range and a `len` range; `Natural.of`, `Positive.of`, `Byte.of` | `matching` (needs the pattern engine, step 6) |
| `string.debug` in literal syntax, uncapped; `t.equal` reports through the same text, capped | `json` (step 5, #50) |
| `==` on every Data value including `Bytes`, `Map`, `Set`; `<` on `Bytes`; built-in `Ord` (every `Int` width, both floats by §4's total order, `String`, `Bytes`) for `sort`, `Map`/`Set` keys and `min`/`max` | `Ord` through a package `impl Ord` (#95) |
| `for` over a `Set` (in order) and a `Map` (`(key, value)` in key order) | |
| A std contract failure fails the test cleanly with a message | Traps as values, `Contract`, limits (#96); `T.min_value`/`T.max_value` (#98); `x.show()`, `x.cmp(y)` on prelude types (#100) |

## Design

**Checker facts** (`Facts` in `types/infer.rs`):
- `std: node → StdRef { owner: &'static str, name }` for every std member the checker types. Recorded in `std_call` (a method on a value), `std_type_member` (`Map.from`, `Int8.of`) and `field_expr`'s `Target::Std` branch (`string.join`, `math.gcd`, `math.pi`). `owner` is the static owner as written in the `.agli` header (`Int8`, `List`, `math`), never read off a run-time value, since `Int8.of` has none.
- `std_call` also inserts into `facts.mut_receivers` for a `mut self` std method, as `receiver_call` does; today it does not, so `xs.push(1)` would lose its write-back.
- `shows: placeholder node → Show` in `interp_show`, settled after the file like `lits`: `Builtin` for a primitive, `()` or a refinement whose root is one; `Item(Item)` for the `show` of the package type's `impl Show` entry, never an inherent `show` (§1 says `{expr}` uses `Show`); `Other(name)` for anything else.
- `refine_of: callee node → Refine` for `R.of` on a package or prelude refinement: `Int(lo, hi)`, `Float(lo, hi, inclusive)`, `Len(lo, hi)` read from the literal bounds of its declaration; `matching` or a bound that is not a literal is `Other`.

**IR** (`agl-ir`, plain data):
- `Program.std: Vec<StdRef { owner: String, name: String }>`, interned by lowering.
- `Expr::Std { op: u32, args: Vec<Arg>, loc }`: a std call (receiver first) or constant (no args). A `mut self` receiver is `Arg::Mut`.
- `Expr::Func(FuncId)` (a named function as a value) and `Expr::CallValue { callee, args, loc }`.
- `Expr::Format(Vec<Expr>)` concatenates string parts; `Expr::Show(Box<Expr>)` is built-in `Show`. A package `show` lowers to an ordinary `Call`. `Stmt::Assert.message` becomes an `Expr`.
- `Expr::RefineOf { check: Refine, value }`: `Some(value)` when the check holds, else `None`.

**Values** (`agl-interp/src/value.rs`):
- `Str(Text)` and `Bytes(Text)`, where `Text { buf: Rc<[u8]>, start, end }`. One buffer type for both, so `slice`, `trim`, `split`, `lines`, `to_bytes` and `to_string` are views (§10) and `compact` copies. A `Str` holds valid UTF-8 at char boundaries by construction; reading it re-validates (`str::from_utf8`, no `unsafe`), falling back to an internal error, never a panic.
- `Map(Rc<Vec<(Value, Value)>>)` and `Set(Rc<Vec<Value>>)`, sorted by key and searched by binary search through the interpreter's comparator, not a `BTreeMap`: #95's `impl Ord` keys must call back into the interpreter.
- `Func(Callable)`, `enum Callable { Named(FuncId) }`; #95 adds closures. Every higher-order native calls `Interp::call_value`.
- `Drop`'s worklist, `equal` and `debug` cover every new variant. `equal` on `Map`/`Set` is entry-wise; a `Func` is never compared (not Data).

**Natives** (`agl-interp/src/natives/`: `mod.rs` table, `num.rs`, `text.rs`, `coll.rs`, `opt.rs`). `Interp::new` resolves each `Program.std` entry once to `fn(&mut Interp, &mut Vec<Value>, Loc) -> Eval<Value>`; one that has no native fails its call with `not built yet … (#95)`. A `mut self` call takes the receiver out of its place (`mem::replace`) after every argument has been evaluated (§7, IN-14: `xs.push(xs.len())` pushes the old length), so its count is one and `Rc::make_mut` updates in place (§15); the native's final `args[0]` is written back. Sized-integer members share one native, working at the value's width.

**One source.** `agl_check::std_members()` lists every `(owner, name)` in the `.agli` files; `agl_interp::natives::has(owner, name)`. A test in `crates/agl/tests/` asserts both directions: every listed member has a native or is on an explicit `#95` list (`Seq.*`, `*.seq`), and every native names a listed member.

**Show and debug.** `Show`: `Int` decimal, `Float`/`Float32` by `float_text` (`12.0`, `2.3333333333333335`, `NaN`, `inf`), `Bool`, `String` raw, `()` as `()`. `string.debug` uses a new uncapped, iterative writer; `t.equal` reports cut its text at 1000 bytes as today.

## Errors and recovery

No diagnostics. A native never panics: every index goes through `get`, every conversion is checked. A std contract failure (a `Natural` argument below zero, `pow` with a negative exponent, `lcm` or `abs` overflow) ends the test: overflow as the core's `trap Overflow`, a negative `Natural` as `not built yet: refinement checks at run time (#106)`.

## Spec gaps

Spec-determined, cited rather than chosen: shifts at or past the width give 0 or all sign bits (§4); `abs`, `pow` overflow trap (§4); `lcm` traps (§13).

- **SR-1** `Int.parse`: optional `-`, ASCII digits, no `+`, `_` or spaces, in range; else `None`. `Float.parse`: `-?d+(.d+)?([eE][+-]?d+)?`, plus Show's spellings `NaN`, `inf`, `-inf` so Show's text reads back; a literal past the range rounds to an infinity (IEEE).
- **SR-2** `Float.round` rounds half away from zero; `round`/`floor`/`trunc` give `None` outside `Int`'s range as well as for NaN and infinities.
- **SR-3** `Float.min`/`max` use §4's total order: `nan.max(1.0)` is NaN, `nan.min(1.0)` is `1.0`; on equal values (`-0.0` and `0.0`) the receiver is returned.
- **SR-4** `slice(from, to)` on `String`, `Bytes` and `List` clamps both ends to the length; `to` below `from` gives an empty result. `String` indexes count scalars, and so does `find`; `find("")` is `Some(0)`.
- **SR-5** An empty separator or pattern: `split("")` gives `[self]`, `replace("", x)` returns the text unchanged. `"".split(",")` is `[""]`. Searching is unaffected: `contains("")` is true, `find("")` is `Some(0)` (SR-4).
- **SR-6** `lines` splits on `\n`, drops a `\r` before it, and drops the empty piece after a final newline. `trim`, `upper`, `lower` use Unicode whitespace and full case mapping.
- **SR-7** `List.zip` ends with the shorter list, as `Seq.zip` does (§13).
- **SR-8** `clamp(low, high)` is `max(low, min(self, high))`, total when `low > high`.
- **SR-9** `checked_div` gives `None` for a zero divisor and `MIN / -1`; `checked_rem` gives `None` for a zero divisor and `Some(0)` for `MIN % -1`, matching the core's `%` (IN-11).
- **SR-10** `gcd` whose result does not fit (`gcd(MIN, 0)`) traps `Overflow`, as `abs(MIN)` does.
- **SR-11** `from_base64` accepts only padded standard base64 whose length is a multiple of 4, with zero unused bits; else `None`.
- **SR-12** Ruled (#120, rev 311): `string.debug` of values with no literal writes an expression that builds them: `Map.from([(k, v)])`, `Set.from([a])`, `math.nan`, `math.inf`, `-math.inf`; `Bytes` as `bytes.from_hex("0aff")` (whose type is `Option<Bytes>`). A `Float32` special value uses the same `math.*` forms, which do not read back as `Float32` (ruled by #126, rev 312: the forms for every width).
- **SR-13** `List.replace`/`remove` out of range return `None` and change nothing. Ruled (#122, rev 311): of keys equal under `Ord` (`0.0`, `-0.0`) the one already present stays: `Set.from` and `Set.insert` keep the present item, `Map.from` and `Map.insert` keep the present key and take the new value.
- **SR-14** Ruled (#120, rev 311): `List`, `Map`, `Set` and tuples do not implement `Show`, so a placeholder of one is E0240 with the advice `{string.debug(xs)}`; the checker's `builtin` says No for them (GN-9). `Option` and `Result` follow the same rule but stay `Unknown` until #121, and their placeholders fail the test as not built, naming #121.
- **SR-15** `<` on `String` is scalar-value order, on `Bytes` byte order (both lexicographic).
- **SR-16** `par_map` runs sequentially, in order: its function is pure (INV-3), so only the first trap, the first item's, is seen.
- **SR-17** A `Natural` argument below zero (`xs.get(-1)` past an unchecked refinement, IN-13) fails the test as not built (#106) rather than running on.
- **SR-19** `list.repeat` and `Bytes.zeroed` past 2^28 items or bytes fail the test as not built (#96) rather than abort the process.
- **SR-18** The transcendental `std.math` functions use the host's libm, whose last bit may differ by platform; cases use only exact points.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `test/0004-std-numbers` | accepts | `Int`, sized-int and `Float` members; `parse` round-trips Show (SR-1..3, SR-8, SR-9); shifts (§4); `Float32.nearest`, Float32 Show `0.1`; Show of floats `12.0`, `2.3333333333333335`; `.of` on refinements; Show of a refinement and of a package `impl Show` beside an inherent `show` |
| `test/0005-std-text` | accepts | `String` members: `len` counts scalars, `split` keeps empty pieces, `replace` every occurrence, `slice` clamps (SR-4..6); `std.string`, `string.debug` literal syntax; `f` literals; `<` on strings and bytes |
| `test/0006-std-bytes` | accepts | `Bytes` members, `std.bytes`: hex lower case and either-case decode, base64 padded (SR-11) |
| `test/0007-std-collections` | accepts | `List`, `Map` (`from`: a later pair wins), `Set`; `sort` stable (`[0.0, -0.0]`), NaN last, `sort_by`, higher-order over named functions; `[nan].contains(nan)`; `mut self` in a loop and `xs.push(xs.len())`; `for` over a `List`, `Map` and `Set` changed in its body; `std.list`; `==` on maps and sets (SR-7, SR-13) |
| `test/0008-std-option-result` | accepts | `Option`, `Result` members, `?` on both through std results |
| `test/0009-std-math` | accepts | constants, `gcd(0, 0)` is 0, `lcm`, exact transcendental points (`sin(0.0)`, `hypot(3.0, 4.0)`) only, since libm differs by platform |
| `test/1005-std-failures` | rejects | `t.equal` mismatches printing `String`, `Bytes`, `List`, `Map`, `Set`, floats in debug text; `abs(MIN)`, `2.pow(64)`, `lcm` overflow, negative `pow` exponent (SR-17); a trap in a named function under `map`; `?` returning `Err` and `None` out of a test; Show of an `Option` (SR-14) |
| `check/1169-show-of-containers` | rejects | E0240 at a `List`, `Map`, `Set` or tuple placeholder, and a `List` passed to `T: Show` (SR-14) |
| `check/1170-main-error-container` | rejects | E0240 on `main`'s error type `List<String>`, advising a wrapper type (SR-14) |
| `check/0067-show-through-debug` | accepts | `f"{string.debug(xs)}"` on a `List`, `Map` and tuple (SR-14) |
| `test/1003-not-built-yet` | rejects | loses `interpolation` and `std_method`; gains `.seq()`, Show through `T: Show`, a std function as a value |
| `crates/agl/tests/std_natives.rs` | both | the one-source check |

## Review

- spec-reviewer (design): fix-then-ship. 8 MAJOR folded in before code: `Show` through the `impl Show` entry, refinements show through their base, `Cancelled`/`Trap`/union Show owners, `Option`/`Result` Show is a checker defect (SR-14), `.of` on refinements in scope, `Float.parse` reads Show's text back, the `mut self` take-out after the arguments, the silent choices SR-7, SR-13, SR-15..18. MINORs folded in: §4 cites for shifts and overflow, SR-5 made consistent, SR-12 widened, #98 and #100 named, the extra cases.
- spec-reviewer (review, f08d187): fix-then-ship. 5 MAJOR fixed in the fix pass: the debug cap missed a last piece crossing 1000 bytes; stale `#94` in lowering now names #98, #100 or #95 (pinned in 1003); 1003 gains Show through `T: Show`, `Ord` through an `impl`, `.max_value`, `.cmp`; 1005 gains a failing `assert` with an `f` message; pins added for SR-2, SR-3, SR-6, SR-10, SR-13, SR-16. MINORs: SR-5 reworded; sized-int coverage widened in 0004; 1005's `?` tests renamed and split; SR-13's key question to ruling #122; float Show exponent thresholds added to ruling #120; a refinement of a refinement deferred (#124).
- rust-reviewer (review, f08d187): fix-then-ship. BLOCKER fixed: `list.repeat` and `Bytes.zeroed` capped (SR-19). 2 MAJOR fixed: ASCII `String` indexing is O(1) (non-ASCII deferred, #123); `Map.from`, `Set.from` sort once and `Set.union` merges. MINORs fixed: one allocation in `Text::from_str`, `to_hex` writes in place, a stale SR cite on shifts; deferred to #123: an in-place update test, O(n) single inserts, `ForEach`'s copy, receiver helpers and the three `int`s.
- spec-reviewer (review 2, 98ede1c): fix-then-ship. 2 MAJOR fixed: a `Float32` special value's debug form does not read back either (ruling #126, pinned in 0005); E0240 now advises `string.debug` for a refinement of a container, and a wrapper type for `main`'s error type (1169, 1170).
- rust-reviewer (review 2, 98ede1c): fix-then-ship. 1 MAJOR (the same `main` advice) fixed; the advice now names `import std.string`; a `List<T>` placeholder is added to 1169.
