<!-- Generated from the diagnostic registry by crates/agl-syntax/tests/docs_diagnostics.rs. Do not edit: run UPDATE_EXPECT=1 cargo test -p agl-syntax --test docs_diagnostics -->

# `test` diagnostics

The `test` area covers test files, `test_` functions and simulation. It has 13 diagnostics. Each entry is the text `agl explain` prints. [Diagnostics](../diagnostics.md) explains names and areas.

## `test-call-forbidden` { #test-call-forbidden }

call to a `test_` function

In a test file, a function whose name starts with `test_` is a test: the runner runs it, and nothing else may call it, since a test's checks report into its own `t`.

**Example.** `test_totals(t)` inside another test.

**Fix.** write the shared steps as a helper whose name does not start with `test_`, and call it from each test.

**Look it up.** `agl explain test-call-forbidden`

## `test-type-forbidden` { #test-type-forbidden }

`Test` named outside a test file

`Test` is a capability that exists only in test files: the `*_test.agl` files beside a module's other files, and the files under `spec/`. A test, or a helper that checks something, takes `t: Test` as a parameter; ordinary code never names the type.

**Example.** `fn check_total(t: Test)` in `src/quotes/quote.agl`.

**Fix.** move the function into `src/quotes/quote_test.agl`.

**Look it up.** `agl explain test-type-forbidden`

## `test-bench-misplaced` { #test-bench-misplaced }

bench outside `spec/`

A bench lives in a file under `spec/`, so that its budget is human-owned. A bench anywhere else, a `*_test.agl` file included, is an error; its body is still checked.

**Example.** `bench "sum" budget(allocs: 0) { ... }` in `src/main.agl`.

**Fix.** move the bench into a file under `spec/`, such as `spec/perf.spec.agl`. That file is a module of its own (`module <package>.spec`): it must `import` the package and sees only its `pub` items.

**Look it up.** `agl explain test-bench-misplaced`

## `test-module-import-forbidden` { #test-module-import-forbidden }

import of a module that holds only test files

Test files are left out of builds. A module made only of test files therefore does not exist in a build, and no other module may import it.

**Example.** `import quotes.fixtures` where the module `quotes.fixtures` has only `*_test.agl` files.

**Fix.** move what is shared into an ordinary module, or stop importing the test module from outside the tests.

**Look it up.** `agl explain test-module-import-forbidden`

## `test-item-use-forbidden` { #test-item-use-forbidden }

test-file item used by code outside the module's test files

Test files are left out of builds, so nothing outside them may refer to an item a test file declares. The module's test files share its namespace and may use each other's items.

**Example.** `src/quotes/quote.agl` calls `fake_deps()`, declared in `src/quotes/quote_test.agl`.

**Fix.** move the item into an ordinary file of the module, or stop using it outside the tests.

**Look it up.** `agl explain test-item-use-forbidden`

## `test-shipped-impl-forbidden` { #test-shipped-impl-forbidden }

`impl` in a test file for a type and interface that ship

An `impl` in a test file must be for a type or an interface declared in a test file: a test must not change which `impl` the shipped code sees.

**Example.** `impl Show for Quote` in `quote_test.agl`, where `Quote` is declared in `quote.agl`.

**Fix.** move the `impl` beside its type, or wrap the type in one the test file declares.

**Look it up.** `agl explain test-shipped-impl-forbidden`

## `test-signature-invalid` { #test-signature-invalid }

`test_` function with another signature

A function whose name starts with `test_` is a test. A test is private, takes no type parameters, has exactly one parameter, of type `Test`, and returns nothing or a `Result<(), E>`. A `test_` function of any other shape is an error, so a test cannot be skipped by a signature slip.

**Example.** `fn test_totals(t: Test, cart: Cart)`, or a `pub fn test_totals(t: Test)`.

**Fix.** give the test the signature `fn test_totals(t: Test)`. For other shapes, rename the function without the `test_` prefix.

**Look it up.** `agl explain test-signature-invalid`

## `test-method-prefix-forbidden` { #test-method-prefix-forbidden }

method named with the `test_` prefix

A test is a top-level function. A method, a type's own or an interface's, must not have a name that starts with `test_`, since it would read as a test that the runner cannot run.

**Example.** `fn Cart.test_total(self)`.

**Fix.** rename the method without the `test_` prefix, or make it a top-level `fn test_total(t: Test)`.

**Look it up.** `agl explain test-method-prefix-forbidden`

## `test-helper-unused` { #test-helper-unused }

helper in a test file that nothing calls

In a test file, every function whose name does not start with `test_` is a helper, and the runner never runs a helper. A helper that nothing calls is an error, so a test whose `test_` prefix was forgotten cannot go unrun in silence. A call from the helper's own body does not count.

**Example.** `fn totals_match(t: Test) { … }` in `cart_test.agl`, called from nowhere.

**Fix.** if it is a test, name it `test_totals_match`; otherwise call it from a test, or remove it.

**Look it up.** `agl explain test-helper-unused`

## `test-simulation-forbidden` { #test-simulation-forbidden }

`std.testing` used outside a test file

The functions of `std.testing` set up the simulated world, and may be used only in test files: the `*_test.agl` files beside a module's other files, and the files under `spec/`. Each takes the simulated `Io` a test gets as `t.io`.

**Example.** `testing.file(io, "a.txt", content: "a")` in `src/main.agl`.

**Fix.** move the call into a test in a `*_test.agl` file, passing `t.io`.

**Look it up.** `agl explain test-simulation-forbidden`

## `test-integration-item-forbidden` { #test-integration-item-forbidden }

integration test item or impl reached from another file

Only integration tests, in `spec/*.integration.agl` files, may use the real `Io`. For the same reason only an integration test file may use an item declared in one, such as a helper that calls `t.system()`, and an `impl` in an integration test file must be for a type declared in an integration test file.

**Example.** `src/quotes/quote_test.agl` calls a helper declared in `spec/net.integration.agl`.

**Fix.** move the item into a file that may use it, or move the use into an integration test file.

**Look it up.** `agl explain test-integration-item-forbidden`

## `test-system-io-forbidden` { #test-system-io-forbidden }

`t.system()` outside an integration test

`t.system()` gives the real `Io`. Only integration tests, in `spec/*.integration.agl` files, may use it; they run only under `agl test --integration`. Every other test runs against the simulated `t.io`.

**Example.** `let io = t.system()` in `src/quotes/quote_test.agl`.

**Fix.** use `t.io`, or move the test into a `spec/*.integration.agl` file.

**Look it up.** `agl explain test-system-io-forbidden`

## `test-inputs-unsatisfiable` { #test-inputs-unsatisfiable }

inputs cannot be generated

`agl test` checks the `ensures` of every pure function whose parameters are `Data`: it generates argument sets from the parameter types, keeps those that satisfy `requires`, and calls the function with 100 of them. When over 90% of the sets it generates fail `requires`, and over 90% of a second round nearer zero, the test fails with this code, at run time, naming the clause most often false: the types let in far more values than the function accepts. When the types hold at most 1,000 argument sets every one is tried, and the test fails only if `requires` refuses them all.

**Example.** `fn hundreds(n: Int) -> Int requires n % 100 * 2 == 86 ensures result == n`.

**Fix.** give the parameter a refinement type that holds what `requires` checks: for `requires n >= 0 && n <= 100`, declare `type Pct = Int in 0..=100` and take `n: Pct`, so every generated value is one the function accepts.

**Look it up.** `agl explain test-inputs-unsatisfiable`
