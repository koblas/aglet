---
title: The AGL bootstrap compiler
hide:
  - navigation
  - toc
---

<div class="landing" markdown>

<div class="landing-hero" markdown>

<div markdown>

# agl {: .landing-title }

<p class="landing-tagline">A programming language for code written by agents and read by people.</p>

<p class="landing-lead">A model writes a change in minutes, and a person still has to decide whether to trust it. AGL is designed for that decision. A signature states what a function can reach, which errors it returns and what it changes. A check that was made weaker is listed for approval. Every mistake gets a diagnostic with a stable name and, where one is known, a fix.</p>

<p class="landing-lead">Each claim is measured against Go, and the results that went against AGL are published with the rest.</p>

[Take the tour](tour/index.md){ .md-button .md-button--primary }
[Why AGL](#why){ .md-button }
[What has been measured](measurements.md){ .md-button }

<p class="landing-strip">MIT · <a href="spec/">specification</a> draft 0.1 · checker, interpreter and a native backend in progress · <a href="#install">build from source</a></p>

</div>

<div class="landing-demo" markdown>

<span class="landing-label">A change that reaches too far</span>

```rust title="src/main.agl"
module app

import std.fs

/// Counts the lines of a file.
fn count_lines(files: FsRead, path: String) -> Result<Int, fs.Error | Cancelled> {
  let text = files.read_string(path)?
  files.remove(path)?
  return Ok(text.lines().len())
}

pub fn main(io: Io, args: List<String>) -> Result<(), fs.Error | Cancelled> {
  let n = count_lines(io.fs.read_only(), "notes.txt")?
  return io.console.print(f"{n} lines")
}
```

<!-- agl: exit 1 -->
```text title="agl check"
src/main.agl:8:9-8:15: error[name-member-unknown] type `FsRead` has no field or method `remove`
  docs: agl explain name-member-unknown
```

<p class="landing-note"><code>count_lines</code> was handed an <code>FsRead</code>, so the call to <code>remove</code> does not compile. Without that line the program prints the count. A reviewer reads the signature and knows the function can read files, can fail in two ways, and can do nothing else.</p>

</div>

</div>

<span class="landing-kicker">01 · Why</span>

## Written by an agent, reviewed by a person {: .landing-h2 #why }

<p class="landing-sub">Go was built to be read quickly and Rust to be safe without a garbage collector. Both let any function open a file or a socket, and both show a deleted test as one more line in a diff. AGL moves what a reviewer has to find out into places the compiler checks. Each choice has a cost, stated beside it.</p>

<div class="landing-cards" markdown>

<div class="landing-card" markdown>

### What a function can reach is a parameter

There are no globals and no ambient I/O. `main` receives the one `Io`, and a function gets a capability only from its caller. `io.fs.read_only()` gives an `FsRead`, which cannot write or delete.

<p class="landing-cost">Cost: one more parameter on every function with an effect, threaded down from <code>main</code>.</p>

[Capabilities](language/capabilities.md)

</div>

<div class="landing-card" markdown>

### A weakened check is listed

An agent that cannot pass a test can change the test. `agl oracle-diff main` lists every contract, refinement and test that a change made weaker, apart from the rest of the diff.

<p class="landing-cost">Cost: it lists and blocks nothing. A person still reads the list and decides.</p>

[`agl oracle-diff`](toolchain/oracle-diff.md)

</div>

<div class="landing-card" markdown>

### Failure is in the type

There is no `null`, no exception and no `unwrap`. A function lists the errors it returns as a closed union, `match` must cover every variant, and an error that is dropped has to be named.

<p class="landing-cost">Cost: longer signatures. A function high in a program lists every kind of failure below it, or wraps them.</p>

[Errors and traps](language/errors.md)

</div>

<div class="landing-card" markdown>

### One spelling, and the fix with the error

Each construct has one form and the formatter owns the layout, so two changes that mean the same look the same. A habit from another language, such as `x += 1`, gets a diagnostic that names the AGL form.

<p class="landing-cost">Cost: fewer shortcuts. No compound assignment, no match guards, no or-patterns.</p>

[Deliberate omissions](language/omissions.md)

</div>

<div class="landing-card" markdown>

### A test gives the same answer every run

Each test gets its own `Io` with a virtual clock, an in-memory file system and a seeded scheduler. A contract on a function runs as a test of its own.

<p class="landing-cost">Cost: the code under test takes its capabilities as parameters. The test cache is not built yet, so every test runs each time.</p>

[Tests](language/tests.md)

</div>

<div class="landing-card" markdown>

### Every task has an owner

A task starts inside a group and cannot outlive it. Every call that waits can be cancelled, and it says so in its result type. There is no `async` and no second kind of function.

<p class="landing-cost">Cost: no way to start work and walk away. A task that outlives a request belongs to a group opened higher up.</p>

[Concurrency](language/concurrency.md)

</div>

</div>

<p class="landing-caption">The same programs in Go, Rust and AGL, with what AGL gives up: <a href="language/compare/">Compared with Go and Rust</a>.</p>

<span class="landing-kicker">02 · Evidence</span>

## Measured against Go, losses included {: .landing-h2 #measured }

<p class="landing-sub">AGL is tested in gates. Each has a pass line and a stop line, set before the run. Two gates passed and one did not.</p>

<div class="landing-measures" markdown>

| Question | Result | Main limit |
| --- | --- | --- |
| Does compiled AGL run as fast as Go? | **Pass.** 0.99 times Go's run time over fourteen programs, and 0.87 times its peak memory. The worst program takes 1.7 times as long | The programs were not held out: the runtime was tuned while they measured it |
| Does a model finish a change in AGL as cheaply as in Go? | **Pass.** All 450 runs passed hidden tests. Cost was 1.05 times Go's with Opus 5.6 and 1.07 times with Sonnet 5.6. Rust was cheaper than both | Ten tasks, Claude models only. The ranges reach past two of the pass lines |
| Do AGL's tools stop more planted mistakes than Go's? | **Not passed.** 21 of 23 each, with tests and a strict Go profile. Without tests and the race detector: AGL 10, Go 5 | No person reviewed anything. AGL has changed since, and the second run is not measured yet |

</div>

<p class="landing-caption">Every number, the pass lines, the limits and what was never measured: <a href="measurements/">What has been measured</a>.</p>

<span class="landing-kicker">03 · Source</span>

## What AGL looks like {: .landing-h2 #source }

<p class="landing-sub">A module that prices items, and its test file. <code>agl check</code> accepts the two files as a package without a diagnostic, and <code>agl test</code> prints the output below.</p>

```rust title="src/main.agl" linenums="1"
module app

import std.time

pub type Percent = Int in 0..=100

/// An amount in cents.
pub type Money = Int in 0..=1_000_000_000

pub type Quote =
  | Priced(total: Money, expires: time.Instant)
  | OutOfStock(sku: String)
  | Unavailable

/// The price after a discount, never more than the price.
pub fn discounted(price: Money, pct: Percent) -> Money
  ensures result <= price
{
  price * (100 - pct) / 100
}

/// Prices one item. A price holds for fifteen minutes.
pub fn quote(clock: Clock, prices: Map<String, Money>, sku: String) -> Quote {
  match prices.get(sku) {
    Some(total) => Priced(total: total, expires: clock.now().plus(time.minutes(15))),
    None => OutOfStock(sku),
  }
}

pub fn describe(quote: Quote) -> String {
  match quote {
    Priced(total, expires) => f"{total} cents until {expires.to_rfc3339()}",
    OutOfStock(sku) => f"{sku} is out of stock",
    Unavailable => "no quote today",
  }
}
```

```rust title="src/main_test.agl"
module app

fn test_discount_takes_a_quarter_off(t: Test) {
  t.equal(discounted(200, 25), want: 150)
}
```

```text title="agl test"
ok    app.test_discount_takes_a_quarter_off
ok    app.discounted.contract

2 tests: 2 passed, 0 failed
```

<div class="landing-callouts" markdown>

| Lines | What they show |
| --- | --- |
| 05, 08 | Two refinements. The checker knows `100 - pct` is 0 to 100 and `price` is at most 1,000,000,000, so the arithmetic on line 19 keeps no overflow check |
| 10–13 | A closed sum type. It is read only by `match`, and every `match` must cover every variant |
| 16–17 | A fully annotated signature with a contract. Types are inferred only inside a body, and `agl test` runs the contract as a test of its own |
| 23 | Effects are parameters. `quote` can read the clock because it was handed a `Clock`; `discounted` cannot, so it is pure |
| 25 | A duration is a library value, `time.minutes(15)`, not a literal. A constructor with two or more fields takes labels |
| Test file | A test is a function named `test_…` in the `_test.agl` file beside the module. It runs with a simulated world |

</div>

<p class="landing-caption">The same ideas one lesson at a time, each with a program to run: <a href="tour/">A tour of AGL</a>.</p>

<span class="landing-kicker">04 · Waiting</span>

## A call that waits is a plain call {: .landing-h2 #waiting }

<p class="landing-sub">There is no <code>async</code>, no <code>await</code> and no second kind of function: a function that can wait takes an <code>Io</code>, or a capability narrowed from it, and its signature says so. Tasks, channels and <code>select</code> are part of the language and its standard library, not a runtime chosen later. A timer is a channel and cancellation travels with the <code>Io</code>, so one <code>select</code> covers a message, a timeout and being stopped. <code>agl run</code> prints the output below.</p>

```rust title="src/main.agl" linenums="1"
module app

import std.task
import std.time

fn count_down(io: Io, out: Sender<String>) -> Result<(), task.Closed | Cancelled> {
  for word in ["three", "two", "one"] {
    io.clock.sleep(time.ms(20))?
    out.send(io, word)?
  }
  return io.clock.sleep(time.hours(1))
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let (tx, rx) = task.channel<String>(io, capacity: 1)
  return io.group(fn(g) -> Result<(), Cancelled> {
    let counter = g.spawn(fn(t) { count_down(t, tx) })
    var heard = "listening"
    while heard != "quiet" {
      g.io.console.print(heard)?
      heard = select {
        word = rx.recv(g.io) => word.or("closed"),
        _ = g.io.clock.after(time.ms(200)).recv(g.io) => "quiet",
      }?
    }
    counter.cancel()
    return g.io.console.print("quiet for 200 ms, stopping")
  })
}
```

```text title="agl run"
listening
three
two
one
quiet for 200 ms, stopping
```

<div class="landing-callouts" markdown>

| Lines | What they show |
| --- | --- |
| 06 | `count_down` can wait because it takes an `Io`. It is declared and called as any other function is |
| 08–09 | A sleep and a send are plain calls that return a `Result`. Each ends with `Err(Cancelled)` when its scope is cancelled |
| 16–17 | A task is started in a group and bound to a name. The group does not return while the task runs, so no task outlives the function that started it |
| 21–24 | `select` makes exactly one of its arms. The second arm is a timer, which is a channel: a timeout needs no syntax of its own |
| 26 | `cancel` ends the one-hour sleep on line 11, and the program stops in about a quarter of a second |

</div>

<p class="landing-caption">One lesson each: <a href="tour/11-tasks/">Tasks</a> and <a href="tour/12-select/">Select</a>. The rules, and the seeded scheduler that makes a concurrent test repeatable: <a href="language/concurrency/">Concurrency</a>.</p>

<span class="landing-kicker">05 · Design</span>

## Deliberate omissions {: .landing-h2 #design }

<p class="landing-sub">Each absence removes a way to write the same thing twice, or a way to hide an effect. When a model writes the idiom from another language anyway, the compiler names the local form.</p>

| | Not in AGL | Write instead | Diagnostic |
| --- | --- | --- | --- |
| D.01 | `null`, `nil`, `undefined` | `Option` | `foreign-null-value` |
| D.02 | `try`, `catch`, `throw` | Return a `Result`; propagate with `?` | `foreign-try-catch` |
| D.03 | `class`, `this`, inheritance | `type`, `fn Type.name(self)` and `impl` | `foreign-class-inheritance` |
| D.04 | `x += 1`, `x++` | `x = x + 1` | `foreign-compound-assignment` |
| D.05 | References and pointers: `&x`, `*p` | Values. Mark `mut` at the parameter and at the call | `foreign-reference-pointer` |
| D.06 | `async`, `await` | A plain call that is passed an `Io` | `foreign-async-await` |
| D.07 | Globals and ambient I/O | Capabilities such as `Clock` and `Fs`, passed as parameters | |
| D.08 | Warnings, and ways to silence a diagnostic | Every diagnostic is an error or a note | |

<p class="landing-caption">The full catalog, and what version 0.1 leaves out: <a href="language/omissions/">Deliberate omissions</a>.</p>

<span class="landing-kicker">06 · Toolchain</span>

## One binary, and every answer in JSON {: .landing-h2 #toolchain }

<p class="landing-sub">The tools are part of the language. Every diagnostic has a stable name, a span and, where one is known, a fix marked <code>safe</code> or <code>review</code>.</p>

| Command | Does | In aglet |
| --- | --- | --- |
| [`agl check`](toolchain/check.md) | Parses and checks; one diagnostic per root cause | Built: names, types, flow, refinements and layout, for a package or a single file |
| [`agl explain <name>`](toolchain/explain.md) | Prints the rule, an example and the fix for a diagnostic | Built |
| [`agl lex <file>`](toolchain/lex-parse.md) | Prints the token stream (a bootstrap aid) | Built |
| [`agl fmt`](toolchain/fmt.md) | Rewrites the layout into canonical form; the rewrites that change what code says (`while true`, a lone `return`) are `agl fix`'s | Built |
| [`agl fix`](toolchain/fix.md) | Applies every `safe` fix, the `format` rewrites included; `--review` also applies `review` fixes | Built |
| [`agl test`](toolchain/test.md) | Checks the package, then runs its tests, doc-comment examples and laws in a simulated world | Built without the test cache: every test runs each time |
| [`agl run`](toolchain/run.md) | Checks the package, then runs `main` in the interpreter | Built for the console, the clock, `Rand`, `Fs`, `Net`, `Proc` and `http` (plain HTTP/1.1; the streaming calls are not built yet) |
| [`agl api`](toolchain/api.md), [`agl query`](toolchain/query.md), [`agl guide`](toolchain/guide.md) | Writes the interface files, answers questions about the checked code, prints the core of the language, sized for a model | Built |
| [`agl oracle-diff`](toolchain/oracle-diff.md) | Lists each contract, refinement and test that is weaker than at a git revision | Built |
| [`agl build`](toolchain/build.md) | Compiles `main` to a native executable through LLVM | Built in part: a program that uses something it does not compile yet is refused with exit status 2 |

<!-- agl: new -->
<!-- agl: file demo.agl
module app

fn grow(n: Int) -> Int {
  var total = n
  total += 1
  let max = 1e9
  total
}
-->
<!-- agl: exit 1 -->
```text title="agl check demo.agl"
demo.agl:5:9-5:11: error[foreign-compound-assignment] there is no `+=`; write `x = x + y`
  docs: agl explain foreign-compound-assignment
demo.agl:6:13-6:16: error[lex-number-invalid] a Float literal needs digits on both sides of the dot
  fix (safe): write `1.0e9`
    6:13-6:16 -> "1.0e9"
  docs: agl explain lex-number-invalid
```

<p class="landing-caption">Every command with its flags and exit statuses: <a href="toolchain/">Toolchain</a>. Every JSON object: <a href="toolchain/json/">JSON output</a>.</p>

<span class="landing-kicker">07 · Status</span>

## Built in the specification's order {: .landing-h2 #status }

<p class="landing-sub">Phase 1 is a checker, an interpreter and the tools, and each of its steps is built except the test cache. Phase 2 is the LLVM backend behind <code>agl build</code>: it compiles part of the language and refuses a program that uses the rest.</p>

```mermaid
flowchart LR
  L["Lexer<br/>built"] --> P["Parser<br/>built"]
  P --> F["Formatter<br/>built"]
  F --> T["Names and types<br/>built"]
  T --> I["Interpreter<br/>agl test, agl run"]
  I --> R["Flow checks, Io,<br/>contracts, tools<br/>built"]
  R --> B["LLVM backend<br/>built in part"]
```

<div class="landing-record" markdown>

<span class="landing-label">Project record · MIT</span>

| | |
| --- | --- |
| Compiler | aglet, a spike written in Rust 1.100.1 |
| Language | AGL, [specification](spec/index.md) draft 0.1 |
| Built | Lexer, parser, formatter, checker, interpreter; `agl check`, `agl fix`, `agl test`, `agl run`, `agl oracle-diff` |
| Built in part | The LLVM backend (`agl build`) |
| Not built yet | The test cache, the streaming `http` calls |
| Stage | An experiment. Its gates decide whether it goes on: [What has been measured](measurements.md) |

<p class="landing-note">AGL is a working name. The <a href="spec/">specification</a> is normative; where this site and it disagree, the specification wins.</p>

</div>

<p class="landing-caption">What each step covers, and the parts of a step that are not built yet: <a href="status/">Status</a>.</p>

<span class="landing-kicker">08 · Install</span>

## Build from source {: .landing-h2 #install }

<p class="landing-sub">aglet is not published to crates.io. The toolchain comes from <a href="https://devenv.sh">devenv</a>, which pins Rust.</p>

```bash
git clone https://github.com/koblas/aglet && cd aglet
direnv allow            # or: devenv shell
agl check path/to/package   # the devenv script runs the compiler through cargo
agl run                     # in a package directory: checks, then runs main
```

<div class="landing-close" markdown>

<span class="landing-kicker">Documents</span>

- [What has been measured](measurements.md): each gate's result, its pass line and its limits.
- [A tour of AGL](tour/index.md): thirteen lessons, each with a program to run and one change to make.
- [AGL by Example](by-example/index.md): short, complete programs with their output, one idea each, in the manner of Go by Example.
- [The language in brief](language/index.md): types, functions, effects and tests, with a link to the page for each feature.
- [Diagnostics](toolchain/diagnostics.md): every diagnostic by name, with its rule and its fix.
- [Language specification](spec/index.md): draft 0.1 in seventeen sections, the normative text.
- [Implementation decisions](https://github.com/koblas/aglet/blob/main/docs/decisions.md): where the specification was silent, what aglet chose, and the case that pins it.
- [Design notes](https://github.com/koblas/aglet/tree/main/docs/design): one per slice of the compiler.
- [Conformance suite](contributing/conformance.md): the contract between implementations.
- [llms.txt](llms.txt): this site, indexed for agents.

<p class="landing-motto">One way to write it, and a reason when it is wrong.</p>

</div>

</div>
