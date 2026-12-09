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

<p class="landing-lead">AGL gives every construct one spelling, keeps every effect in a function's signature, and answers every mistake with a diagnostic that names the rule and carries a fix. <strong>aglet</strong> is its bootstrap compiler, written in Rust, and a spike: it exists to find out whether the design holds up.</p>

[Read the source example](#source){ .md-button .md-button--primary }
[Build from source](#install){ .md-button }

</div>

<div class="landing-record" markdown>

<span class="landing-label">Project record · MIT</span>

| | |
| --- | --- |
| Compiler | aglet, a spike |
| Language | AGL, specification draft 0.1 |
| Built | Lexer, parser (valid input) |
| Next | Parser recovery, formatter |
| Target | Gate G1: the Phase 1 suite passes |
| Written in | Rust 1.100.1, pinned by devenv |

<p class="landing-note">AGL is a working name. The specification is normative; where this site and it disagree, the specification wins.</p>

</div>

</div>

<span class="landing-kicker">01 · Source</span>

## What AGL looks like {: .landing-h2 #source }

<p class="landing-sub">A module that prices items. The parser in this repository reads it without a diagnostic; the checker that would prove the contract is not built yet.</p>

```rust title="shop/quotes.agl" linenums="1"
module shop.quotes

import std.time

type Percent = Int in 0..=100

type Quote =
  | Priced(total: Money, expires: time.Instant)
  | OutOfStock(sku: Sku)
  | Unavailable

/// The price after a discount, never more than the price.
pub fn discounted(price: Money, pct: Percent) -> Money
  ensures result <= price
{
  price.percent(100 - pct)
}

// In the module's test file, `quote_test.agl`:
fn test_discount_takes_a_quarter_off(t: Test) {
  t.equal(discounted(Money.usd(200), 25), want: Money.usd(150))
}

/// Prices one item. A price holds for fifteen minutes.
pub fn quote(clock: Clock, prices: Map<Sku, Money>, sku: Sku) -> Quote {
  match prices.get(sku) {
    Some(total) => Priced(total: total, expires: clock.now().plus(time.minutes(15))),
    None => OutOfStock(sku),
  }
}

pub fn describe(quote: Quote) -> String {
  match quote {
    Priced(total, expires) => f"{total} until {expires.to_rfc3339()}",
    OutOfStock(sku) => f"{sku} is out of stock",
    Unavailable => "no quote today",
  }
}
```

<div class="landing-callouts" markdown>

| Lines | What they show |
| --- | --- |
| 05 | A refinement. `100 - pct` stays inside `0..=100` by interval arithmetic, so line 16 needs no run-time check |
| 07–10 | A closed sum type. It is read only by `match`, and every `match` must cover every variant |
| 13–14 | A fully annotated signature with a contract. Types are inferred only inside a body |
| 19–21 | A test that sits next to the function it names and runs with a simulated world |
| 24 | Effects are parameters. `quote` can read the clock because it was handed a `Clock`; `discounted` cannot, so it is pure |
| 26 | A duration is a library value, `time.minutes(15)`, not a literal. A constructor with two or more fields takes labels |

</div>

<span class="landing-kicker">02 · Design</span>

## Deliberate omissions {: .landing-h2 #design }

<p class="landing-sub">Each absence removes a way to write the same thing twice, or a way to hide an effect. When a model writes the idiom from another language anyway, the compiler names the local form.</p>

| | Not in AGL | Write instead | Code |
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
| `agl check` | Parses and checks; one diagnostic per root cause | Syntax and format |
| `agl explain <name>` | Prints the rule, an example and the fix for a diagnostic | Built |
| `agl lex <file>` | Prints the token stream (a bootstrap aid) | Built |
| `agl fmt` | Rewrites the layout into canonical form; the rewrites that change what code says (`while true`, a lone `return`) are `agl fix`'s | Built |
| `agl fix` | Applies every `safe` fix, the `format` rewrites included; `--review` also applies `review` fixes | Built |
| `agl test`, `agl run` | Runs tests and programs in the interpreter | `agl test`: the core language. `agl run`: not yet |
| `agl build` | Compiles through the Rust backend | Phase 2 |

```text
$ agl check demo.agl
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

<p class="landing-sub">Phase 1 is a checker, an interpreter and the tools. It is done when the conformance suite passes and gate G1 is met.</p>

```mermaid
flowchart LR
  L["Lexer<br/>done"] --> P["Parser<br/>valid input done"]
  P --> F["Formatter"]
  F --> T["Names and types"]
  T --> I["Interpreter<br/>agl test"]
  I --> R["Flow checks, Io,<br/>contracts, tools"]
  R --> G{{"Gate G1"}}
```

<p class="landing-caption">What each step covers and where it stands: <a href="status/">Status</a>.</p>

<span class="landing-kicker">05 · Install</span>

## Build from source {: .landing-h2 #install }

<p class="landing-sub">aglet is not published to crates.io. The toolchain comes from <a href="https://devenv.sh">devenv</a>, which pins Rust.</p>

```bash
git clone https://github.com/koblas/aglet && cd aglet
direnv allow            # or: devenv shell
agl check path/to/src   # the devenv script runs the compiler through cargo
```

<div class="landing-close" markdown>

<span class="landing-kicker">Documents</span>

- [Design brief and language specification](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76). The "Language specification" tab is normative.
- [The language in brief](language/index.md): types, functions, effects and tests, with pointers into the specification.
- [Implementation decisions](https://github.com/koblas/aglet/blob/main/docs/decisions.md): where the specification was silent, what aglet chose, and the case that pins it.
- [Design notes](https://github.com/koblas/aglet/tree/main/docs/design): one per slice of the compiler.
- [Conformance suite](contributing/conformance.md): the contract between implementations.
- [llms.txt](llms.txt): this site, indexed for agents.

<p class="landing-motto">One way to write it, and a reason when it is wrong.</p>

</div>

</div>
