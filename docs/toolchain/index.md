# Toolchain

One binary, `agl`, holds every tool, and every command can answer in JSON
([the specification, section 14](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76)). The tools are part of the language:
an implementation without them does not conform. This page lists what the
specification defines and what aglet builds today.

## Commands

| Command | Does | In aglet |
| --- | --- | --- |
| `agl check [path]` | Parses and checks `path` (default `.`). Reports every diagnostic it can, one per root cause, and prints nothing when the code is clean | Built. A directory with an `agl.toml` is checked as a package: names, types, flow, refinements and layout. A single file, or a directory with no `agl.toml`, gets the lexer and parser checks only |
| `agl explain <name>` | Prints the rule, an example and the fix for one diagnostic | Built. An unknown name exits with status 2 |
| `agl fix [--review]` | Applies every `safe` fix of the package in the current directory; with `--review`, also every `review` fix | Built. It prints `fixed <file>` for each file it changes, then the diagnostics that remain |
| `agl fmt [paths]` | Rewrites files into the canonical layout. It changes no code: `agl fix` applies the code rewrites | Built. A file with a syntax error is reported and left as it is |
| `agl test [filter]` | Checks the package, then runs the tests whose cache key changed | Built without the cache: it runs every test whose qualified name contains `filter`, doc-comment examples and laws included. `--seed <n>` seeds each test's simulated world, `--explore <n>` reruns each test under `n` further seeds, and `--integration` adds the tests of `spec/*.integration.agl` files. `--all` and `--copies` are not built yet and exit with status 2 |
| `agl run [-- args]` | Checks the package, then runs `main` in the interpreter with the real `Io` | Built for the console and the clock. `Fs`, `Net`, `Proc`, `Rand` and `io.console.read_line` are not built yet under the real `Io` and stop with exit status 2 |
| `agl build [--release]` | Compiles through the Rust backend | Not built yet (Phase 2) |
| `agl api [path] [--check] [--diff <rev>]` | Writes the `api.agli` interface files, verifies them, or labels the change since a git revision as patch, minor or major | Built |
| `agl guide` | Prints a compact language reference sized for a model's context | Built: at most 40,000 bytes, every code block checked by `crates/agl/tests/guide.rs`; `--json` gives its sections |
| `agl query <question>` | Answers a question about the package in the current directory from the checked code | Built for eight questions, listed below |
| `agl lex <file>` | Prints the token stream of one file. A bootstrap aid, not in the specification | Built |
| `agl parse <file>` | Prints the syntax tree of one file. A bootstrap aid, not in the specification | Built |
| `agl lock`, `agl oracle-diff`, `agl refactor`, `agl mutate`, `agl bench` | Dependency locking, protected-path review, semantic edits, mutation testing, benchmarks | Not built yet, and not in the binary: `agl` reports an unrecognised subcommand and exits with status 2 |

`agl build` is in the binary and not built yet. It prints
`agl: this command is not implemented yet in the bootstrap compiler` and exits
with status 2.

`--json` is a global flag: it goes before or after the command, and makes the
command print one JSON object per line.

### `agl query`

| Question | Answers |
| --- | --- |
| `agl query members <type>` | Every member of a type: fields, methods, associated functions and the interfaces it implements |
| `agl query find "<shape>"` | The functions and methods whose signature fits a shape such as `String, String -> Int`, or failing those the closest ones |
| `agl query def <name>` | Where a name is declared, with its signature and doc comment |
| `agl query refs <name>` | Every use of a function, method or constant |
| `agl query callers <fn>` | Every call of a function or method |
| `agl query impls <name>` | The types that implement an interface, or the interfaces a type implements |
| `agl query overflow <fn>` | Each integer operation of a function that keeps its overflow check |
| `agl query interval <path:line:col>` | What the checker knows about an integer expression, and why |

## Exit status

| Status | Meaning |
| --- | --- |
| 0 | Clean |
| 1 | Diagnostics or failures were reported |
| 2 | A usage or internal error |

A program under `agl run` exits 0 when `main` returns
`Ok`, 1 when it returns `Err`, and 101 on a trap. `agl run` also exits 1 when
the package fails to check.

## Limits

The interpreter that runs tests and evaluates constants enforces these limits
([the specification, section 15](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76)). A test that passes one traps and fails alone; the run goes on.

| Limit | Value | Past it |
| --- | --- | --- |
| Call depth | 50,000 calls | Trap `StackOverflow` |
| Nesting | The interpreter's stack, 1 GiB less 64 MiB | Trap `StackOverflow` |
| Heap | 512 MiB per test, or per constant | Trap `OutOfMemory` |
| Compile-time evaluation | 100,000,000 steps per constant initialiser | Error `type-constant-unfinished` from `agl check`, not a trap |
| Test steps | 1,000,000,000 steps per test, across all its tasks | The test fails, kind `steps`; not a trap |

`agl check` evaluates every constant's initialiser of a package that has no
other diagnostic. A step is one expression evaluated, or one item a sequence
yields. An initialiser that traps is `type-constant-traps`; one still running when its budget
is spent is `type-constant-unfinished`. A test has a budget of its own, counted over every task it
starts, so a test that never ends fails at the same step on every machine,
naming the task that was running. `isolate` does not catch it.

A package can lower these limits in `agl.toml`. This is a setting of aglet,
the bootstrap toolchain, not of the language; its conformance cases use it to
reach each limit without using much memory:

```toml
[bootstrap.limits]
calls = 2000      # call depth
heap_mib = 16     # heap per test or constant, in MiB
stack_mib = 16    # interpreter stack, in MiB; never above the default
steps = 1000000   # steps per constant initialiser, and per test
```

Each value is a positive integer, and each one left out keeps its default. Any
other key in the table makes `agl.toml` unreadable (`package-manifest-invalid`).

## Diagnostics

Text output, from `agl check` on a file with two mistakes:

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

The same second diagnostic with `--json`, pretty-printed here:

```json
{
  "code": "lex-number-invalid",
  "severity": "error",
  "message": "a Float literal needs digits on both sides of the dot",
  "span": {
    "file": "demo.agl",
    "start": { "line": 6, "col": 13 },
    "end": { "line": 6, "col": 16 }
  },
  "related": [],
  "fixes": [
    {
      "title": "write `1.0e9`",
      "applicability": "safe",
      "edits": [
        {
          "span": {
            "file": "demo.agl",
            "start": { "line": 6, "col": 13 },
            "end": { "line": 6, "col": 16 }
          },
          "replace": "1.0e9"
        }
      ]
    }
  ],
  "docs": "agl explain lex-number-invalid"
}
```

- `severity` is `error` or `note`. There are no warnings and no way to
  silence a diagnostic.
- Lines and columns start at 1. Columns count Unicode scalar values.
- A `safe` fix removes its diagnostic and cannot change the meaning of code
  that already compiled. A `review` fix changes behaviour or guesses intent.
- Output is ordered by file, then position, and is the same on every run.

Diagnostic names, their areas and `agl explain`: [Diagnostics](diagnostics.md).

## Token stream

`agl lex` prints one token per line: position, kind, source text, and the
cooked value when it differs from the text.

<!-- agl: file total.agl
let s = f"n: {n}"
-->
```text title="agl lex total.agl"
    1:1 keyword      "let"
    1:5 lower        "s"
    1:7 punct        "="
    1:9 fstring_start "f\""
   1:11 string_part  "n: "
   1:14 interp_open  "{"
   1:15 lower        "n"
   1:16 interp_close "}"
   1:17 string_end   "\""
   1:18 newline      "\n"
    2:1 eof          ""
```

With `--json` it prints the array that the lexer's conformance cases record in
`tokens.json`.
