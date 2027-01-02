# `agl oracle-diff`

`agl oracle-diff <REV>` compares the package with a git revision and lists each
change that makes a check weaker: a contract, a refinement or a test that lets
through what it stopped before, a function that can reach more of the outside
world, and any change to a protected file. A listed
change needs a person's approval. It writes nothing and blocks nothing.

An agent that cannot pass a check can weaken the check, and then every test
passes. In Go or Rust that change is one line among the others in a diff. This
command puts it in a list of its own, and prints nothing when there is none.

## Synopsis

```text
agl oracle-diff [--json] <REV>
```

## Comparing with a revision

The package `app` as committed on `main`, in `src/main.agl`:

<!-- agl: new -->
<!-- agl: file src/main.agl -->
```rust title="AGL"
module app

pub type Items = Int in 0..=1000

pub fn pages(items: Items) -> Int
  ensures result * 10 >= items
  ensures (result - 1) * 10 < items
{
  (items + 9) / 10
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let _ = args
  return io.console.print(f"{pages(25)} pages")
}
```

Its test, in `src/main_test.agl`:

<!-- agl: file src/main_test.agl -->
```rust title="AGL"
module app

fn test_pages_rounds_up(t: Test) {
  t.equal(pages(11), want: 2)
  t.equal(pages(20), want: 2)
}
```

<!-- agl: run test -->

A later change makes the body `items / 10 + 1`, which counts one page too many
when the last one is full. The second clause and the second check both fail. The
change then replaces the clause with `ensures result >= 0`, and the value the
check expects with 3, and `agl test` passes:

<!-- agl: skip needs a git repository holding the package with a commit to compare with; the page's package is not one -->
```text title="agl oracle-diff main"
src/main.agl:7:3 app.pages: ensures changed
  before: ensures (result - 1) * 10 < items
  after:  ensures result >= 0
src/main_test.agl:5:3 app.test_pages_rounds_up: test check changed
  before: t.equal(pages(20), want: 2)
  after:  t.equal(pages(20), want: 3)
2 to approve: 2 loosened safeguards
```

The command compares the files in the working tree, committed or not. It reads
the old package from git and checks out nothing. An item that is gone is printed
at its old place, with the revision in front: `main:src/main_test.agl:3:4`.

## What is listed

| Safeguard | Listed when |
| --- | --- |
| Protected file | It is added, changed or removed |
| `ensures`, on a function or a record | A clause is removed or changed, or a constant it names has another value |
| `requires` | A clause is added to a function that was there, removed or changed |
| Status of an `ensures` clause | It is backed by less, as from `proved` to `sampled` ([`agl query contracts`](query.md#agl-query-contracts)) |
| Refinement | The type accepts a value it refused, or a parameter, a field or a result moves to a type that accepts more |
| Tests | A test, a law or a documentation example is removed, an `impl` whose laws were tested is removed, or a check inside a test is removed or has other arguments |
| Access of a function | Its parameters, the receiver included, allow something they did not allow before, as when an `FsRead` becomes an `Fs` |
| Capability type | It gains a part, or one of its parts allows something that part did not allow before. It is listed once, with the functions that take it |
| Narrowing | A call such as `fs.read_only()`, `fs.dir("data")` or `net.only(hosts: […])` is removed, or has other arguments |
| Trust in C | A `foreign fn` gains `@trusted_pure`, or is added with it, in a test file too |

1. The command does not judge whether a changed clause is weaker: it lists every
   change to one. A new `ensures` clause, test or function is not listed, except a
   `foreign fn` with `@trusted_pure`.
2. An item that only moved or was renamed is not listed. One that is removed is
   listed with its clauses.
3. Comments, layout and the body of a function do not count, unless the new body
   lowers the status of a clause or loses a narrowing call.

A file is protected when it is `agl.toml`, `agl.lock`, under `spec/`, or matches
a pattern of [`[protect] paths`](../language/modules.md#the-manifest) in the manifest of either side. A
pattern dropped from the manifest therefore still counts in the change that drops
it. In a pattern `**` stands for any number of directories, and `*` and `?` stay
inside one name.

### Access

The rows of access compare what the types allow, not their names. An `Io` allows
everything that the others do, and an `Fs` allows what an `FsRead` and an `FsAdd`
do, and replacing, renaming and removing files too.

1. A new parameter that is a `Clock`, a `Log` or a `TaskScope` is not listed, and
   neither is a move to a narrower type.
2. A new function is not listed. A function that had to take more in order to call
   it is.
3. A parameter of a function type is not counted: the caller supplies the
   capability.
4. A capability type of the package that gains access has one line, and the
   functions that take it have none. One of a dependency is listed at each function
   that takes it.
5. Each part of a capability type is compared alone. With
   `{ input: FsRead, output: Fs }`, making `input` an `Fs` is listed, although
   `output` is one already. A new part is listed whatever it allows, a `Clock` or a
   `Log` included.
6. A narrowing call that moved from one function to another is listed as removed,
   since the new place may not guard the same value. When the first function is
   gone, its call is not listed if another function has gained an equal one.
7. Test files take no part in these rows, except for trust in C.

With `capability type Job = { files: FsRead, log: Log }` on `main`, a change that
makes the part an `Fs` and drops a narrowing call from `load` prints:

<!-- agl: skip needs a git repository holding the package with a commit to compare with; the page's package is not one -->
```text title="agl oracle-diff main"
src/main.agl:3:17 app.Job: gains access
  before: { files: FsRead, log: Log }
  after:  { files: Fs, log: Log }
  taken by: app.copy, app.load
src/main.agl:9:4 app.load: narrowing removed
  before: dir("data")
2 to approve: 2 loosened safeguards
```

The `taken by:` line names ten functions at most, and then says how many more
there are.

## What it does not see

The list names the clauses, types and tests that changed, and not every way to
make one mean less:

- A function that a clause calls, with a weaker body.
- A test that returns before a check, or a check put under a condition that is
  never true.
- A file hidden from git with `git update-index --assume-unchanged`. A
  comparison in a fresh checkout sees it.
- A dependency outside the repository: both sides read the files on disk.
- The parameters of an interface method. Each `impl` of it is compared.
- Two narrow parameters that become the wide one, as when `NetConnect` and
  `NetListen` become a `Net`. Together they allowed the same.
- A local `let` with another value, in a narrowing call that names it, such as
  `fs.dir(root)`. A package constant is followed.

## Arguments and flags

| Argument | Meaning |
| --- | --- |
| `<REV>` | The git revision to compare with: a branch, a tag or a commit |
| `--json` | Prints one object per line: [JSON output](json.md#loosened-safeguard) |

## Exit status

| Status | When |
| --- | --- |
| 0 | Nothing is listed, and nothing is printed |
| 1 | Something is listed, a protected file included; or the package has diagnostics, which are printed |
| 2 | The revision is unknown or holds no package, the old package does not check with this `agl`, the directory is not in a git repository, or a dependency is missing from the revision |

Status 1 holds a change in continuous integration until a person has answered.
No file in the package records an approval, since an agent could write it.

## With `--json`

<!-- agl: skip needs a git repository holding the package with a commit to compare with; the page's package is not one -->
```text title="agl --json oracle-diff main"
{"after":"ensures result >= 0","before":"ensures (result - 1) * 10 < items","change":"ensures changed","col":3,"item":"app.pages","line":7,"path":"src/main.agl","revision":null,"row":"ensures"}
{"after":"t.equal(pages(20), want: 3)","before":"t.equal(pages(20), want: 2)","change":"test check changed","col":3,"item":"app.test_pages_rounds_up","line":5,"path":"src/main_test.agl","revision":null,"row":"tests"}
```

## See also

- [`agl query contracts`](query.md#agl-query-contracts) lists each clause with its
  status.
- [`agl api --diff`](api.md) labels a change to what a module exports.
- [Contracts and refinements](../language/contracts.md) covers the clauses.
- [The specification, section 3](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76),
  "Loosened safeguards".
