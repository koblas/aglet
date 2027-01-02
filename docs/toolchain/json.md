# JSON output

`--json` is a global flag of `agl`: it goes before or after the command, and
every command accepts it. With it a command prints machine-readable JSON, one
object per line, in place of its text. The text and the JSON carry the same
facts in the same order, and the exit status does not change.

```text
agl --json check
agl check --json
```

## What each command prints

| Command | With `--json` |
| --- | --- |
| [`agl check`](check.md) | One [diagnostic](#diagnostic) per line |
| [`agl fix`](fix.md) | One [file action](#file-action) per rewritten file, then one diagnostic per line for what remains |
| [`agl fmt`](fmt.md) | The diagnostics of a file that does not parse, on standard error. Nothing for a file it formats |
| [`agl test`](test.md) | One [test result](#test-result) per test, then a summary |
| [`agl run`](run.md) | The diagnostics of a package that does not check. The program's own output, a returned error and a trap stay text |
| [`agl build`](build.md) | The diagnostics of a package that does not check, or that has a `todo` under `--release`. The refusal of something not compiled yet and a `clang` failure stay text |
| [`agl api`](api.md) | One file action per file written or removed; with `--check`, diagnostics; with `--diff`, one [interface change](#interface-change) object |
| [`agl query`](query.md) | One [answer](#query-answers) per line |
| [`agl explain`](explain.md) | One [explanation](#explanation) |
| [`agl guide`](guide.md) | One [guide](#guide) object |
| [`agl lex`, `agl parse`](lex-parse.md) | One array of [tokens, or a tree](#tokens-and-trees), then diagnostics on standard error |

## Rules for every object

- One object is one line, ended by a line feed, with no line break inside it.
  The tree of `agl --json parse` is the exception: it is printed over several
  lines.
- The keys of an object are in alphabetical order, and the lines are in the
  order of the text form, so the output of a run is the same bytes every time.
- A line is not wrapped in an array, and there is no closing object: a reader
  takes lines until the stream ends. An empty output is a valid answer, such
  as a clean `agl check`.
- Lines and columns start at 1. A column counts Unicode scalar values, not
  bytes.
- A path is as the text form prints it: relative to the package directory,
  with `/`. No object holds a time or a duration.
- The JSON goes to the stream the text would go to. Diagnostics of `agl check`
  are on standard output; those of `agl fmt`, `agl lex` and `agl parse` are on
  standard error.
- A usage error, and any line that starts with `agl:`, is text on standard
  error with or without the flag. It comes with exit status 2, so a reader
  that sees status 2 does not parse the output.

## Diagnostic

Printed by `agl check`, `agl fix`, `agl api --check`, `agl fmt`, `agl lex`,
`agl parse`, and by `agl test`, `agl run`, `agl api` and `agl query` for a
package that does not check. The specification defines this shape
([the specification, section 14](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76)).

```rust title="AGL, rejected"
module app

pub type Status = | Open | Closed

pub fn label(s: Status) -> String {
  match s {
    Open => "open",
  }
}
```

```text title="agl --json check"
{"code":"match-arms-not-exhaustive","docs":"agl explain match-arms-not-exhaustive","fixes":[{"applicability":"safe","edits":[{"replace":"    Closed => todo,\n","span":{"end":{"col":1,"line":8},"file":"src/main.agl","start":{"col":1,"line":8}}}],"title":"add arm Closed => todo"}],"message":"match does not cover `Closed`","related":[{"message":"variant declared here","span":{"end":{"col":34,"line":3},"file":"src/main.agl","start":{"col":28,"line":3}}}],"severity":"error","span":{"end":{"col":4,"line":8},"file":"src/main.agl","start":{"col":3,"line":6}}}
```

The same object, laid out:

```json
{
  "code": "match-arms-not-exhaustive",
  "docs": "agl explain match-arms-not-exhaustive",
  "fixes": [
    {
      "applicability": "safe",
      "edits": [
        {
          "replace": "    Closed => todo,\n",
          "span": {
            "end": {
              "col": 1,
              "line": 8
            },
            "file": "src/main.agl",
            "start": {
              "col": 1,
              "line": 8
            }
          }
        }
      ],
      "title": "add arm Closed => todo"
    }
  ],
  "message": "match does not cover `Closed`",
  "related": [
    {
      "message": "variant declared here",
      "span": {
        "end": {
          "col": 34,
          "line": 3
        },
        "file": "src/main.agl",
        "start": {
          "col": 28,
          "line": 3
        }
      }
    }
  ],
  "severity": "error",
  "span": {
    "end": {
      "col": 4,
      "line": 8
    },
    "file": "src/main.agl",
    "start": {
      "col": 3,
      "line": 6
    }
  }
}
```

| Field | Holds |
| --- | --- |
| `code` | The diagnostic's name, the argument of `agl explain`. A name is stable once released; a retired name is never used again |
| `severity` | `error` or `note`. There are no warnings |
| `message` | The sentence the text form prints. Its wording may change between versions: a tool matches on `code` |
| `span` | Where: `file`, and `start` and `end` as `line` and `col`. The end is exclusive |
| `related` | Other places the message refers to, each a `span` and a `message`. Empty when there are none |
| `fixes` | The repairs, alternatives to one another. Empty when there are none |
| `fixes[].title` | What the fix does |
| `fixes[].applicability` | `safe` or `review` |
| `fixes[].edits` | The edits of the fix, applied together: each replaces a `span` with the `replace` text. A span with equal start and end is an insertion |
| `docs` | The command that prints the rule |

A diagnostic about an integer interval, such as
`contract-refinement-not-proved`, has three more fields: `known`, what the
checker knows about each expression as `expr` and `range`; `needed`, the
`range` or the `clause` that had to hold and what it is `for`; and `because`,
the reasons, each a `span` and a `message`.

<!-- agl: file src/main.agl -->
```rust title="AGL, rejected"
module app

pub type Percent = Int in 0..=100

pub fn raised(pct: Percent) -> Percent {
  pct + 1
}
```

```text title="agl --json check"
{"because":[{"message":"`pct + 1` is computed from its operands","span":{"end":{"col":10,"line":6},"file":"src/main.agl","start":{"col":3,"line":6}}},{"message":"`pct` is a parameter of type `Percent`","span":{"end":{"col":27,"line":5},"file":"src/main.agl","start":{"col":15,"line":5}}}],"code":"contract-refinement-not-proved","docs":"agl explain contract-refinement-not-proved","fixes":[{"applicability":"review","edits":[{"replace":"Percent.of(pct + 1)","span":{"end":{"col":10,"line":6},"file":"src/main.agl","start":{"col":3,"line":6}}}],"title":"check it with `Percent.of`, which returns an `Option<Percent>`"},{"applicability":"review","edits":[{"replace":"(pct + 1).clamp(low: 0, high: 100)","span":{"end":{"col":10,"line":6},"file":"src/main.agl","start":{"col":3,"line":6}}}],"title":"clamp it into `Percent`"}],"known":[{"expr":"pct + 1","range":"1..=101"}],"message":"this value may be more than 100","needed":{"for":"`Percent`","range":"0..=100"},"related":[],"severity":"error","span":{"end":{"col":10,"line":6},"file":"src/main.agl","start":{"col":3,"line":6}}}
```

## File action

Printed by `agl fix` and `agl api` for each file they change.

```json
{"action":"fixed","file":"src/main.agl"}
```

| Field | Holds |
| --- | --- |
| `file` | The file, relative to the package |
| `action` | `fixed`: `agl fix` rewrote it. `wrote`: `agl api` wrote the interface file. `removed`: `agl api` removed an interface file that belongs to no module |

A real run of each is on [`agl fix`](fix.md#with-json) and
[`agl api`](api.md#with-json).

## Test result

Printed by `agl test`, one per test as it ends, then one summary.

<!-- agl: file src/main.agl -->
```rust title="AGL"
module app

pub fn half(n: Int) -> Int {
  n / 2
}
```

<!-- agl: file src/main_test.agl -->
```rust title="AGL"
module app

fn test_half_of_an_even_number(t: Test) {
  t.equal(half(10), want: 5)
}

fn test_half_rounds_up(t: Test) {
  t.equal(half(7), want: 4)
}
```

<!-- agl: exit 1 -->
```text title="agl --json test"
{"failures":[],"passed":true,"seed":0,"test":"app.test_half_of_an_even_number"}
{"failures":[{"kind":"check","lines":["  got:  3","  want: 4"],"message":"t.equal: the values differ","return_trace":[],"return_trace_dropped":0,"span":{"file":"src/main_test.agl","start":{"col":3,"line":8}},"trap":null}],"passed":false,"seed":0,"test":"app.test_half_rounds_up"}
{"summary":{"failed":1,"passed":1,"tests":2}}
```

| Field | Holds |
| --- | --- |
| `test` | The qualified name: module, then function |
| `passed` | `true` when `failures` is empty |
| `seed` | The seed of the run reported: the first seed that failed, or the base seed |
| `failures` | What went wrong, in order. A test can have several: a failed `t.equal` does not stop it |
| `failures[].kind` | One of the kinds below |
| `failures[].message` | The first line of the text form |
| `failures[].lines` | The further lines of detail, such as `got` and `want` |
| `failures[].span` | The place: `file` and `start`. It has no `end`. `null` when the failure has no place |
| `failures[].trap` | The kind of trap, such as `Assertion`, when `kind` is `trap`; otherwise `null` |
| `failures[].return_trace` | For a returned `Err`, the places it passed through, each a span with `file` and `start` |
| `failures[].return_trace_dropped` | How many places of a long trace were left out |

| `kind` | The test |
| --- | --- |
| `check` | Failed a `t.equal`, `t.not_equal` or `t.check`, and went on |
| `fail` | Called `t.fail` |
| `trap` | Trapped |
| `returned-err` | Returned `Err` |
| `deadlock` | Had no task that could run and no timer pending |
| `steps` | Passed its step budget |
| `generation` | Could not generate values that meet a refinement or a `requires` |
| `no-stand-in` | Made a foreign call with no stand-in registered |
| `misuse` | Used a test call against its rule |
| `not-built` | Reached something the interpreter does not run yet |
| `internal` | Met a fault of the toolchain; the run exits with status 2 |

The last line of a run is the summary: `{"summary":{…}}` with the counts
`tests`, `passed` and `failed`. A package that does not check prints
diagnostics and no summary.

## Interface change

Printed by `agl api --diff <REV>`: one object.

```json
{"changes":[{"change":"added","item":"doubled","module":"app.pricing"}],"label":"minor"}
```

| Field | Holds |
| --- | --- |
| `label` | `patch`, `minor` or `major`: the largest label among the changes |
| `changes[].module` | The module of the item |
| `changes[].item` | The item |
| `changes[].change` | `added`, `removed`, `changed` or `deprecated` |

## Loosened safeguard

Printed by [`agl oracle-diff <REV>`](oracle-diff.md): one object per change, and no
count at the end.

```json
{"change":"changed","path":"agl.toml","row":"protected"}
{"after":"ensures result >= 0","before":"ensures (result - 1) * 10 < items","change":"ensures changed","col":3,"item":"app.pages","line":7,"path":"src/main.agl","revision":null,"row":"ensures"}
```

| Field | Holds |
| --- | --- |
| `row` | `protected`, `ensures`, `requires`, `status`, `refinement`, `tests`, `access`, `capability-type`, `narrowing` or `trust` |
| `change` | For a protected file `added`, `changed` or `removed`; otherwise what happened, such as `ensures removed` |
| `path`, `line`, `col` | The place. A protected file has only `path` |
| `revision` | `null` for a place in the package as it is, or the revision when the item is gone |
| `item` | The qualified name of the function, type or test |
| `before`, `after` | The text on each side, or `null` |
| `taken_by` | Only for `capability-type`: the names of all the functions that take the type, sorted |

## Query answers

`agl query` prints one object per answer. Real runs are on
[`agl query`](query.md#with-json).

| Question | Object |
| --- | --- |
| `members`, `find`, `def` | An item: `kind`, `name`, `owner`, `module`, `signature`, and its place as `path`, `line`, `col` |
| `def` | An item, with `doc`: the lines of its doc comment |
| `find` | An item, with `note` on a close answer: how it differs from the shape |
| `impls` | `kind`, `name`, `module`, and the place of the `impl` as `path`, `line`, `col` |
| `refs` | A place: `path`, `line`, `col` |
| `callers` | A place, with `from`: the function that holds the call, or `null` at top level |
| `contracts` | A place, with `function`, `clause`: its text, and `kind`. For `ensures`, `status`: `proved`, `every input`, `sampled` or `unchecked`. For `requires`, `proved` and `checked`: how many calls do each |
| `overflow` | A place, with `op`: the operator |
| `copies` | A place, with `op`: the method that writes, `place`: the collection it writes, `loop`: the `line` and `col` where the loop starts, and `held_by`: the other owners, each with `name`, `param` (whether it is a parameter), the `line` and `col` where it is bound, and `when`: `key` or `item` when it is an owner only if that is present, else `null` |
| `interval` | One object: `span`, `expr`, `known` and `because`, as in a diagnostic about an interval |

An item's `kind` is `fn`, `method`, `assoc_fn`, `field`, `const`, `type` or
`interface`, and `impl` for an `impl` line of `members`. `owner` is the type a
member belongs to, or `null` for a module's own item. The place of an item of
the prelude or the standard library is three `null`s. These objects carry a
place as three flat fields, where a diagnostic carries a `span`.

## Explanation

Printed by `agl explain <name>`: one object with `code`, `summary`, `explain`
and `provisional`. A real one is on [`agl explain`](explain.md#with-json).
`agl explain <topic>` prints one object with `topic`, the name, and `body`, the
topic's Markdown.

## Guide

Printed by `agl guide`: one object.

| Field | Holds |
| --- | --- |
| `title` | The guide's `#` heading |
| `sections[].id` | A short name derived from the section's heading |
| `sections[].title` | The section's `##` heading |
| `sections[].body` | The Markdown under the heading |

## Tokens and trees

`agl --json lex` prints one array of token objects, each with `at`
(`line:col`), `kind`, `text`, and `value` when the cooked value differs from
the text. `agl --json parse` prints nested arrays: a node is an array of its
kind and its children, and a token is a string. Real ones are on
[`agl lex` and `agl parse`](lex-parse.md#with-json).

## See also

- [Diagnostics](diagnostics.md): how names are built, and every name by area.
- [Conformance suite](../contributing/conformance.md): the cases record
  diagnostics in this shape.
