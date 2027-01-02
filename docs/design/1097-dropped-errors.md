# 1097: Dropping an error has to name it

**Implements:** DOC-SPEC 9 (new part "Dropping an error"), 7 (`guard let`), 13 (`Result`), 14. **Status:** built

## Scope
Three rules, outside test files only. A test may drop an error on purpose, and its assertions are what judge it.
1. `Result` has no `or`. `Result.ok` may be called in test files only. `Option` keeps its `or`.
2. An arm that catches an error without naming it must give another error.
3. A function cannot declare an error that it never returns.

Not here: `is_ok` and `is_err` ask a question and stay. `agl oracle-diff` has no row for this, since the compiler refuses what a row would list.

## Design
- **Rule 1.** `or` leaves `Result` in the prelude, the interpreter and the backend. A call is `name-member-unknown`, and its help says to use `match` or `?`. `ok` outside a test file is `call-result-ok-forbidden`, at the name.
- **Rule 2, `match-error-ignored`.** It judges a `_` that covers an `Err` which still has a name:
  - the `_` of an `Err(_)`, at any depth of a pattern;
  - a wider `_`, such as the arm `_` or the `_` of `Ended(_)`, when another arm of the same `match` opens the `Result` at that place with `Ok(...)` or `Err(...)`, or when that `Result` is the matched value itself. A `..` that skips such a `Result` counts as its `_`. A `_` beside an `Err(p)` in the same pattern, where `p` names or binds an error, is not judged: `(Err(e), _) => Err(e)`. So `(Ok(x), Ok(y)) => …, _ => 0` is judged and `Ended(_) => 1` alone is not;
  - the `else _` of `guard let Ok(p)`.
  It is judged only when the arm can be reached and the errors that earlier arms leave over include one that a pattern can name here: a case of a sum, or a record or newtype whose constructor this module may use. `String`, another plain prelude type, an interface value, and an opaque type of another module have no such name, so a `_` left over for those alone passes. An error type that is a type parameter is judged: a helper that drops any caller's error would bring `or` back. The message there says to return the error or pass it on.

  Every way out of the arm or block must then be an error:
  - its value, through blocks, `if` and `match`, is an `Err(...)` expression, a tuple, record or variant written with an `Err(...)` in it, or an assignment of an `Err(...)`, anywhere in the arm's own statements, after which the arm may also leave by `break` or `continue`; or it has type `Never` because it traps;
  - each `return` in it returns an `Err(...)` expression. A `?` in it is fine;
  - it has no `break` or `continue` of a loop around it, since those drop the error.
  A `Result` that was matched by its name and is read again, in the arm or after the `match`, is not dropped, so neither is its error: `_ => return r`. A name that is written again in a loop around the `match` does not count: the next turn may overwrite it. A `return` inside a closure is not a way out of the arm. The report is at the `_`. The message names the error type and lists up to three patterns that name what is left over (`Err(fs.NotFound(_))`), each of which compiles, or says to bind the error and use it. No fix: which errors are harmless is the author's to say.
- **Around rule 2.** `name-binding-unused` on the error of `Err(e)` or of `else e` offers `_` as its fix only when rule 2 would accept the `_`. Where the report cannot know that, it has no fix. Its help then says to name the error or use it.
- `let _ = e`, where `e` is a binding an `Err` pattern or `else e` made, and `let _ = r.is_ok()` or `r.is_err()`, are `call-discard-forbidden` outside test files: each drops the error with no name.
- **Rule 3, `type-error-never-returned`.** For a function or method with a body whose declared result is `Result<T, E>`, collect the error types the body can return:
  - from each tail expression and `return`, through blocks, `if` and `match`: `Err(x)` gives the type of `x`, `Ok(...)` gives none, and any other expression gives the error type it has before it is widened to the declared one;
  - from each `?` outside a closure: the operand's error type.
  A member of `E` that no collected type covers is reported, at the result type, one report for the function that lists every such member. When none of `E` is returned, the message says to drop `Result`.
- **When rule 3 is silent.** The method is one an interface asks for, whichever module of the package holds the `impl`. The function is `main`, whose result has to be a `Result`. The member is a type parameter. The body has `todo`, has an error of its own, or never returns. A call of the function by itself gives no evidence, so it is skipped; other recursion counts.
- It errs on the quiet side: a type that inference takes from the declared result counts as returned.

## Errors and recovery
`match-error-ignored`, `call-result-ok-forbidden`, `type-error-never-returned` are new. Rules 2 and 3 run only on a body whose types are known, so neither adds to another error in the same place. An arm reported by rule 2 still counts for exhaustiveness. An arm that cannot be reached is `match-arm-unreachable` alone.

## Spec gaps
| Id | Question | Choice |
| --- | --- | --- |
| ER-1 | Do the rules hold in test files? | No |
| ER-2 | Is a trap in the arm "another error"? | Yes. The program stops and says why |
| ER-3 | `Err(_) => backup(io)`, a second try that is a `Result` | Refused: when it succeeds, the first error is gone |
| ER-4 | `Err(_) => None`, `Err(_) => { failures = failures + 1 }` | Refused, as any value that is not an error |
| ER-5 | Two functions with one signature, where one cannot fail, passed as a value | The one that cannot fail is wrapped: `fn(x) { Ok(f(x)) }` |
| ER-6 | How finely is a sum error judged? | By type. A variant that is never returned is not reported, because the type belongs to its module |
| ER-7 | `is_ok`, `is_err` | They stay, since the answer is used. `let _ =` of one is refused |
| ER-8 | An error with no name to write, such as a `String` | `_` passes. For a type parameter it does not, since a two-line helper would then drop every error |
| ER-9 | A whole part of an error set, `Err(e is stream.Error) => {}` | Refused already, as an unused binding. Write its cases, or use `e` |
| ER-12 | Ways round that stay | `r.map_err(fn(e) { Blank })` and then `Err(Blank) => 0`. It is written out, and the new type is the name |
| ER-13 | Documentation examples | Exempt, as test files are: `agl test` runs them |
| ER-10 | `(_, k) => k`, `Ended(_) => 1`, `let _ = e.show()` | Accepted: a value is dropped that nobody opened, or the error was used. `agl query wildcards` lists the first two |
| ER-11 | An interface of another package, implemented there for this package's type | The method is judged as any other. The type's package cannot see the `impl` |

## Migration
Cases, docs, `bench`, `g1`, `g3/agl` and `g4/agl` that break a rule change: name the error, or drop what is never returned. In `g3` and `g4` only what the compiler requires changes, and the two stay identical outside tests. A case keeps what it pins.

## Conformance plan
| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0202-error-named` | accepts | each form of rule 2 that passes, ER-2, ER-8, ER-10, a `?` in the arm |
| `check/0205-error-replaced-by-raise` | accepts | `Err(x)?` in the arm |
| `check/0203-declared-error-returned` | accepts | each way rule 3 counts an error, and where it is silent |
| `check/0204-dropped-error-in-test` | accepts | ER-1 |
| `check/1718-result-or-unknown` | rejects | rule 1 |
| `check/1719-result-ok-outside-test` | rejects | rule 1 |
| `check/1720-error-ignored` | rejects | rule 2, ER-3, ER-4, every way out |
| `check/1721-error-ignored-guard` | rejects | `else _`, `break` |
| `check/1723-error-dropped-by-name` | rejects | the unused binding with no fix, `let _ =` of an error or of `is_ok`, ER-9, an unreachable arm reported once |
| `fix/1016-error-binding-unused` | accepts | the fix where `_` passes, and none where it does not |
| `check/1722-declared-error-not-returned` | rejects | rule 3, one report for a function, ER-6, recursion |

## Review
- spec-reviewer (design, f0b454a3): fix-then-ship; 1 BLOCKER and 5 MAJOR applied before the build
- spec-reviewer (review, b32aaa3f): fix-then-ship; 4 MAJOR and 3 MINOR fixed in the fix pass, the rest recorded as ER-12 and ER-13
- rust-reviewer (review, b32aaa3f): fix-then-ship; 3 MAJOR and 2 MINOR fixed in the fix pass
- spec-reviewer (round 2, 41f972b7): fix-then-ship; 5 MAJOR fixed

## Seen, not filed
- `agl build` does not compile a trapping arm in a `match` used as a value, `Err(_) => { assert false, "…" }`, or `guard let Ok(x) = … else e`.
- `let (_, k) = (f(), 2)` and `for _ in results` drop a `Result` with no report.
