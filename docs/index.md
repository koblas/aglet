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

<p class="landing-strip">source language · lossless syntax tree · interpreter · Rust backend · conformance suite</p>

<p class="landing-lead">AGL gives every construct one spelling, keeps every effect in a function's signature, and answers every mistake with a diagnostic that names the rule and, where one is known, carries a fix. <strong>aglet</strong> is its bootstrap compiler, written in Rust, and a spike: it exists to find out whether the design holds up.</p>

[Take the tour](tour/index.md){ .md-button .md-button--primary }
[Read the source example](#source){ .md-button }
[Build from source](#install){ .md-button }

</div>

<div class="landing-record" markdown>

<span class="landing-label">Project record · MIT</span>

| | |
| --- | --- |
| Compiler | aglet, a spike |
| Language | AGL, specification draft 0.1 |
| Built | Lexer, parser, formatter, checker, interpreter; `agl check`, `agl fix`, `agl test`, `agl run` |
| Not built yet | The Rust backend (`agl build`), the test cache, files and the network under `agl run` |
| Target | Gate G1: the Phase 1 suite passes |
| Written in | Rust 1.100.1, pinned by devenv |

<p class="landing-note">AGL is a working name. The specification is normative; where this site and it disagree, the specification wins.</p>

</div>

</div>

<span class="landing-kicker">01 · Source</span>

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

<span class="landing-kicker">02 · Design</span>

## Deliberate omissions {: .landing-h2 #design }

<p class="landing-sub">Each absence removes a way to write the same thing twice, or a way to hide an effect. When a model writes the idiom from another language anyway, the compiler names the local form.</p>

| | Not in AGL | Write instead | Diagnostic |
| --- | --- | --- | --- |
| D.01 | `null`, `nil`, `undefined` | `Option` | `foreign-null-value` |
| D.02 | `try`, `catch`, `throw` | Return a `Result`; propagate with `?` | `foreign-try-catch` |
| D.03 | `class`, `this`, inheritance | `type`, `impl` and `self` | `foreign-class-inheritance` |
| D.04 | `x += 1`, `x++` | `x = x + 1` | `foreign-compound-assignment` |
| D.05 | References and pointers: `&x`, `*p` | Values. Mark `mut` at the parameter and at the call | `foreign-reference-pointer` |
| D.06 | `async`, `await` | A plain call that is passed an `Io` | `foreign-async-await` |
| D.07 | Globals and ambient I/O | Capabilities such as `Clock` and `Fs`, passed as parameters | |
| D.08 | Warnings, and ways to silence a diagnostic | Every diagnostic is an error or a note | |

<p class="landing-caption">The full catalog, and what version 0.1 leaves out: <a href="language/omissions/">Deliberate omissions</a>.</p>

<span class="landing-kicker">03 · Toolchain</span>

## One binary, and every answer in JSON {: .landing-h2 #toolchain }

<p class="landing-sub">The tools are part of the language. Every diagnostic has a stable name, a span and, where one is known, a fix marked <code>safe</code> or <code>review</code>.</p>

| Command | Does | In aglet |
| --- | --- | --- |
| `agl check` | Parses and checks; one diagnostic per root cause | Built. A package gets names, types, flow, refinements and layout; a single file gets the lexer and parser checks |
| `agl explain <name>` | Prints the rule, an example and the fix for a diagnostic | Built |
| `agl lex <file>` | Prints the token stream (a bootstrap aid) | Built |
| `agl fmt` | Rewrites the layout into canonical form; the rewrites that change what code says (`while true`, a lone `return`) are `agl fix`'s | Built |
| `agl fix` | Applies every `safe` fix, the `format` rewrites included; `--review` also applies `review` fixes | Built |
| `agl test` | Checks the package, then runs its tests, doc-comment examples and laws in a simulated world | Built without the test cache: every test runs each time |
| `agl run` | Checks the package, then runs `main` in the interpreter | Built for the console and the clock. `Fs`, `Net`, `Proc` and `Rand` are not built yet under the real `Io` |
| `agl api`, `agl query`, `agl guide` | Writes the interface files, answers questions about the checked code, prints a language reference sized for a model | Built |
| `agl build` | Compiles through the Rust backend | Not built yet (Phase 2); exits with status 2 |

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

<p class="landing-caption">Every command, the exit statuses and the JSON shape: <a href="toolchain/">Toolchain</a>.</p>

<span class="landing-kicker">04 · Status</span>

## Built in the specification's order {: .landing-h2 #status }

<p class="landing-sub">Phase 1 is a checker, an interpreter and the tools, and each of its steps is built. Phase 2, the Rust backend behind <code>agl build</code>, is not built yet.</p>

```mermaid
flowchart LR
  L["Lexer<br/>built"] --> P["Parser<br/>built"]
  P --> F["Formatter<br/>built"]
  F --> T["Names and types<br/>built"]
  T --> I["Interpreter<br/>agl test, agl run"]
  I --> R["Flow checks, Io,<br/>contracts, tools<br/>built"]
  R --> B["Rust backend<br/>not built yet"]
```

<p class="landing-caption">What each step covers, and the parts of a step that are not built yet: <a href="status/">Status</a>.</p>

<span class="landing-kicker">05 · Install</span>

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

- [Design brief and language specification](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76). The "Language specification" tab is normative.
- [A tour of AGL](tour/index.md): eleven lessons, each with a program to run and one change to make.
- [The language in brief](language/index.md): types, functions, effects and tests, with a link to the page for each feature.
- [Diagnostics](toolchain/diagnostics.md): every diagnostic by name, with its rule and its fix.
- [Implementation decisions](https://github.com/koblas/aglet/blob/main/docs/decisions.md): where the specification was silent, what aglet chose, and the case that pins it.
- [Design notes](https://github.com/koblas/aglet/tree/main/docs/design): one per slice of the compiler.
- [Conformance suite](contributing/conformance.md): the contract between implementations.
- [llms.txt](llms.txt): this site, indexed for agents.

<p class="landing-motto">One way to write it, and a reason when it is wrong.</p>

</div>

</div>
