<!-- Generated from the diagnostic registry by crates/agl-syntax/tests/docs_diagnostics.rs. Do not edit: run UPDATE_EXPECT=1 cargo test -p agl-syntax --test docs_diagnostics -->

# `closure` diagnostics

The `closure` area covers what a closure may capture. It has 4 diagnostics. Each entry is the text `agl explain` prints. [Diagnostics](../diagnostics.md) explains names and areas.

## `closure-parameter-type-missing` { #closure-parameter-type-missing }

function literal's parameter type cannot be inferred

A parameter of a function literal takes its type from the function type expected at that place, or has it written out. A literal bound to a name with no expected type, and with an unannotated parameter, has neither.

**Example.** `let inc = fn(n) { n + 1 }`.

**Fix.** write the parameter's type, as in `fn(n: Int)`, or pass the literal where a function type is expected. A tuple-pattern parameter, as in `fn((a, b))`, has no place for a type: name the parameter with its type, as in `fn(pair: (Int, Int))`, and take it apart in the body.

**Look it up.** `agl explain closure-parameter-type-missing`

## `closure-capture-immutable` { #closure-capture-immutable }

closure assigns to a captured variable

A closure captures by value and works on its own copy, so assigning to a captured `var` or `mut` parameter, passing it as `mut`, or calling a `mut self` method on it would change nothing outside the closure.

**Example.** `apply(fn(k) { seen = seen + k })`.

**Fix.** return the new value from the closure and assign it outside: `seen = seen + apply(fn(k) { k })`.

**Look it up.** `agl explain closure-capture-immutable`

## `closure-resource-capture-forbidden` { #closure-resource-capture-forbidden }

closure captures a resource

A resource is linear: it is never copied, and a closure captures by value. Only a literal written directly as the argument of `group`, `within`, `shielded` or `spawn` may use a surrounding resource: the first three run it once, in the calling task, lending what it only uses and taking what it finishes or gives away; `spawn`'s task takes all it uses. Any other closure that needs a resource takes it as a parameter.

**Example.** `apply(fn(k) { file.size() })` where `file: fs.File`, or `io.isolate(fn(i) { r.close() })`.

**Fix.** `with_file(file, fn(f) { f.size() })`.

**Look it up.** `agl explain closure-resource-capture-forbidden`

## `closure-capability-capture-forbidden` { #closure-capability-capture-forbidden }

closure captures a capability or task

A closure must not capture a capability or a task: it could carry the authority out of the scope that owns it. A closure that needs authority declares a parameter for it. The one exception: a function literal written directly as the argument of `within` or `shielded` runs once, in the calling task, and may capture a task, so `g.io.within(d, fn(w) { t.join() })` is a timed join.

**Example.** `apply(fn(k) { tick(io.clock) })`.

**Fix.** `g.spawn(fn(t) { fetch(t, url) })`, taking the capability as the closure's parameter.

**Look it up.** `agl explain closure-capability-capture-forbidden`
