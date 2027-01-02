<!-- Generated from the diagnostic registry by crates/agl-syntax/tests/docs_diagnostics.rs. Do not edit: run UPDATE_EXPECT=1 cargo test -p agl-syntax --test docs_diagnostics -->

# `match` diagnostics

The `match` area covers patterns, exhaustiveness and `guard let`. It has 18 diagnostics. Each entry is the text `agl explain` prints. [Diagnostics](../diagnostics.md) explains names and areas.

## `match-arms-not-exhaustive` { #match-arms-not-exhaustive }

`match` does not cover every value

The arms of a `match` together cover every value of the scrutinee's type: every variant of a sum, `true` and `false`, every member of an error union, the whole range of an integer type. There are no guards. A `String` or a `Float` needs a `_` or name arm.

**Example.** `match status { Pending => 0, Shipped(eta) => eta }` where `Status` also has `Lost`.

**Fix.** add an arm for each missing case; the safe fix adds `Lost => todo,` for you to fill in.

**Look it up.** `agl explain match-arms-not-exhaustive`

## `match-coverage-uncheckable` { #match-coverage-uncheckable }

`match` is too large to check for exhaustiveness

A `match` whose patterns are too many or too nested for the checker to prove that every value is covered is reported, never accepted unchecked.

**Example.** a `match` over a tuple of several large sums, with an arm for each combination.

**Fix.** split the `match` into smaller ones, such as an outer `match` on one part and an inner `match` on the rest.

**Look it up.** `agl explain match-coverage-uncheckable`

## `match-arm-unreachable` { #match-arm-unreachable }

`match` arm is never reached

Arms are tried in order, so an arm whose values the arms above it already match never runs.

**Example.** `match o { Some(n) => n, None => 0, Some(1) => 1 }`.

**Fix.** remove the arm, or move it above the arm that covers it.

**Look it up.** `agl explain match-arm-unreachable`

## `match-binding-pattern-refutable` { #match-binding-pattern-refutable }

`let`, `for` or parameter pattern can fail to match

The pattern of a `let`, a `for` loop or a lambda's tuple parameter must match every value of its type, as a name, `_`, a tuple pattern or a record pattern does. A pattern that can fail, such as `Some(x)`, a literal or a variant of a sum with two or more variants, is taken apart with `match`; `Some(p)` and `Ok(p)` also with `guard let`.

**Example.** `let Some(x) = cache.get(key)`.

**Fix.** `guard let Some(x) = cache.get(key) else { todo }`, then write the `else` block; in a function that returns a `Result`, `let Ok(x) = r` is `let x = r?`; or a `match` over every case.

**Look it up.** `agl explain match-binding-pattern-refutable`

## `match-loop-pattern-invalid` { #match-loop-pattern-invalid }

`while let` pattern is not `Some(p)`

`while let` evaluates an `Option` before each pass: `Some(p)` binds `p` and runs the body, and `None` ends the loop. No other pattern is allowed. A form that matched `Ok` would end the loop on an error and drop it.

**Example.** `while let Ok(line) = read(io) { … }`.

**Fix.** loop over an `Option` (`while let Some(line) = read(io)? { … }`), or use `while` with a `match` in the body.

**Look it up.** `agl explain match-loop-pattern-invalid`

## `match-loop-pattern-refutable` { #match-loop-pattern-refutable }

pattern inside `while let Some(…)` can fail to match

The pattern inside the `Some(…)` of a `while let` must match every value, so that the only way out of the loop is `None`. A pattern that can fail would end the loop on a value the program never looked at.

**Example.** `while let Some(0) = xs.get(i) { … }`.

**Fix.** bind a name, `while let Some(x) = xs.get(i) { … }`, and use `match` in the body for the cases of `x`.

**Look it up.** `agl explain match-loop-pattern-refutable`

## `match-guard-pattern-invalid` { #match-guard-pattern-invalid }

`guard let` pattern is not `Some` or `Ok`

`guard let` binds the success of an `Option` or a `Result`, or leaves the enclosing scope. Its pattern is `Some(p)` or `Ok(p)`. A value with more cases is taken apart with `match`.

**Example.** `guard let Err(e) = r else { … }`, or `guard let None = x else { … }`.

**Fix.** `guard let Ok(v) = r else problem { … }`, or a `match` over every case.

**Look it up.** `agl explain match-guard-pattern-invalid`

## `match-guard-pattern-refutable` { #match-guard-pattern-refutable }

pattern inside a `guard let` wrapper can fail to match

The pattern inside the `Some(…)` or `Ok(…)` of a `guard let` must match every value, since the only way past the `else` branch is the failure of the wrapper itself. A pattern that can fail would leave the scope on a value the program never looked at.

**Example.** `guard let Some(0) = x else { … }`.

**Fix.** bind a name, `guard let Some(n) = x else { … }`, and use `match` for the cases of `n`, or use `match` over every case.

**Look it up.** `agl explain match-guard-pattern-refutable`

## `match-guard-not-diverging` { #match-guard-not-diverging }

`guard` `else` block can fall through

The `else` block of a `guard let` has type `Never`: it ends in `return`, `break`, `continue` or a trap (`todo`, `assert false`), in a `for { }` that no `break` leaves, or in an `if` or `match` all of whose branches do. A block that can reach its end would run the code after the guard without the bound names.

**Example.** `guard let Some(n) = o else { io.log.warn("none") }`.

**Fix.** end the block with `return …`, `break`, `continue` or `todo`.

**Look it up.** `agl explain match-guard-not-diverging`

## `match-error-ignored` { #match-error-ignored }

`_` drops an error without naming it

A `_` that covers an `Err` may not turn it into a success: the error would be gone and nobody would know which. This holds for the `_` of `Err(_)`, for a wider `_` over the `Result` that is matched or that another arm opens, for a `..` that skips such a `Result`, and for the `else _` of a `guard let Ok(p)`. The `_` passes when every way out of its arm or block is another error: an `Err(…)` value, alone or in a tuple, a record or a variant, a `return` of one, an assignment of one, or a trap. It passes beside an `Err(p)` that names an error in the same pattern, and when the `Result` was matched by its name and is read again. It also passes when no error left for it has a name to write, as for a `String`. An error type that is a type parameter does not pass: return the error, or pass it on. Test files are exempt.

**Example.** `match load(io) { Ok(c) => c, Err(_) => default }`.

**Fix.** name each error that is harmless, `Err(fs.NotFound(_)) => default`, and return the rest, `Err(e) => return Err(e)`; or give another error, `Err(_) => return Err(BadConfig)`.

**Look it up.** `agl explain match-error-ignored`

## `match-pattern-mismatch` { #match-pattern-mismatch }

pattern cannot match the value's type

Every pattern in a `match` or `let` is checked against the type of the value it takes apart. A constructor pattern names a variant of one sum type, and a literal or tuple pattern has a type of its own; if that type is not the value's, the pattern can never match. Arms written for one wrong type are reported once, at the first arm.

**Example.** `match n { Some(x) => … }` where `n: Int`, or `Circle(r)` as an arm of a `match` on a `Result`.

**Fix.** write patterns of the value's own type, or match on the value you meant.

**Look it up.** `agl explain match-pattern-mismatch`

## `match-field-count-mismatch` { #match-field-count-mismatch }

constructor pattern has the wrong number of sub-patterns

A constructor pattern gives one sub-pattern for each field of the variant. A variant with no fields is written alone, without parentheses; a variant with fields is written with a pattern list; a variant with one field takes exactly one pattern.

**Example.** `Red(x)` where `Red` has no fields, `Circle` alone where `Circle` has a field, or `Wrapper(a, b)` where `Wrapper` has one field.

**Fix.** write the variant with a pattern for each of its fields, or alone when it has none.

**Look it up.** `agl explain match-field-count-mismatch`

## `match-field-form-invalid` { #match-field-form-invalid }

sub-pattern is labeled where it should be positional, or the reverse

A variant with one field takes its sub-pattern positionally, without a label: `Wrapper(x)`. A variant with several fields names each sub-pattern by its field, as `field` or `field: pattern`; a bare pattern with no field name does not say which field it is for.

**Example.** `Wrapper(value: x)` where `Wrapper` has one field, or `Point(1, 2)` where `Point` has the fields `x` and `y`.

**Fix.** drop the label on a one-field variant (the fix removes it), and give each sub-pattern of a several-field variant its field name (when the sub-patterns are all positional, one per field, the fix labels them).

**Look it up.** `agl explain match-field-form-invalid`

## `match-field-unknown` { #match-field-unknown }

pattern names a field the variant does not have

A labeled sub-pattern must name a field the variant declares. A name that is not one of its fields cannot be matched. With several fields, a bare name is the field's own name: `Rect(width, height)`.

**Example.** `Point(z)` or `Point(z: 0)` where `Point` has the fields `x` and `y`.

**Fix.** use one of the variant's field names, or bind another name with `field: name`, as `Point(x: a, y: b)`. When the sub-patterns are all positional, one per field, the fix labels them.

**Look it up.** `agl explain match-field-unknown`

## `match-field-duplicate` { #match-field-duplicate }

pattern names a field twice

Each field of a variant appears at most once in one pattern. A second sub-pattern for the same field has no value left to match.

**Example.** `Point(x, x: 0)` where `Point` has the fields `x` and `y`.

**Fix.** name each field once; bind the value under one name and test it afterwards if both are needed.

**Look it up.** `agl explain match-field-duplicate`

## `match-field-order-invalid` { #match-field-order-invalid }

pattern fields are not in declaration order

The fields of a pattern are written in the order the variant declares them, so a pattern reads the same way the variant is built.

**Example.** `Point(y, x)` where `Point` declares `x` then `y`.

**Fix.** reorder the sub-patterns to follow the declaration.

**Look it up.** `agl explain match-field-order-invalid`

## `match-field-missing` { #match-field-missing }

pattern leaves out fields without `..`

A pattern names every field of its variant. To leave the rest out on purpose, end the list with `..`; without it, a field that is not named is an error rather than being ignored.

**Example.** `Point(x)` where `Point` has the fields `x` and `y`.

**Fix.** name the missing fields, or end the list with `..`: `Point(x, ..)`.

**Look it up.** `agl explain match-field-missing`

## `match-rest-unused` { #match-rest-unused }

`..` in a pattern that already names every field

A `..` ends a field list to skip the fields not named before it. When every field is already named, the `..` skips nothing and is an error, so a later field added to the variant is not hidden by a `..` that looks harmless.

**Example.** `Point(x, y, ..)` where `Point` has the fields `x` and `y`.

**Fix.** remove the `..` (the fix does), or leave a field unnamed so that it skips something.

**Look it up.** `agl explain match-rest-unused`
