# 3. Modules and packages

!!! note "Draft 0.1, revision 1020, copied 2 January 2027"
    This page is a copy of the specification's text and is not edited here.
    The specification states the language; aglet does not build all of it
    yet. [Status](../status.md) lists what is built, and each page under
    [The language in brief](../language/index.md) has a "Not built yet"
    section where aglet is behind.

A package is a directory with an `agl.toml`. An agl.toml that is not TOML, holds a table or value of the wrong shape, or has a top-level table this spec does not define is error package-manifest-invalid at that value or table name, and the message names the closest known table. A module is a directory of `.agl` files under `src/`. Every file in it starts with the same `module` line, and the files share one namespace.

```text
my_service/
  agl.toml
  src/
    main.agl              module my_service
    quotes/
      quote.agl           module my_service.quotes
      pricing_rules.agl   module my_service.quotes
      api.agli            generated interface file, committed
  spec/
    quotes.spec.agl       human-owned behavior tests
```

- **Module path.** The package name, then the directory path under `src/`. A `module` line that disagrees with its path is error name-module-line-mismatch. `src/spec/` is not a module path, because the test modules under `spec/` at the package root take that name (section 12); a file there is error name-spec-directory-forbidden, and the fix is to rename the directory.
- **Imports.** `import ledger.accounts` binds one qualifier, the last segment: `accounts`. Every item from another module is written `qualifier.item`, whether a function, a type, a variant or a constant: `accounts.post(...)`, `accounts.Entry`, `accounts.Overdrawn`. The qualifier is always a single token. A dotted qualifier at a use, as in `ledger.accounts.post(...)`, is error name-qualifier-invalid. A member of an imported type follows the type, as in `billing.Money.usd(200)`. There are no selective imports and no wildcard imports.
- **Where an import comes from.** The first segment of the path decides, and there are three cases. `std` is the standard library. The package's own name, which is the first segment of the file's `module` line, is this package. Any other first segment must be a handle declared under `[dependencies]` in `agl.toml`; an unknown one is error import-module-unknown, and the diagnostic lists the declared handles. A source file never names a location or a version, so adding a dependency always changes the manifest, which is a protected path.
- **Handles.** A handle is the consumer's name for a dependency. It need not match the name the dependency gives itself, so two packages that both call themselves `utils` can be `acme_utils` and `beta_utils`. A handle is a lower-case name, unique in its manifest, and is never `std` or the package's own name (package-handle-duplicate, package-handle-invalid). A package can import only what its own manifest declares; the dependencies of a dependency are not visible to it.
- **Aliases.** When two imports in one file would bind the same qualifier, that is error import-qualifier-duplicate, and one of them takes an alias: `import ledger.client as ledger_client`. An alias is legal only where the plain import would clash (import-alias-redundant; the safe fix removes it). Across a package, a module has at most one alias (import-alias-duplicate; the fix uses the existing one), and an alias names at most one module (import-alias-ambiguous, with no fix), so an alias reads the same in every file that uses it. A plain qualifier is the module's last segment and is settled per file.
- **Pinned packages.** A git dependency names an exact revision. `agl lock` writes `agl.lock`, which records the source, the revision and a content hash for every package in the build, and is a protected path. A check, test or build fails when the lock file is missing an entry or out of date (package-lock-missing, package-lock-stale), or when a fetched package does not match its hash (package-hash-mismatch). A build holds one revision of each package. When two manifests ask for different revisions of one package, that is error package-revision-duplicate, and an entry for that package in the root manifest decides. A package is identified by the location it is fetched from.
- **Variants.** A variant from another module is named through that module, as in `quotes.Priced`. Variant names are unique within a module (name-variant-duplicate).
- **Cycles.** The import graph is acyclic (import-cycle-forbidden).
- **Visibility.** An item is private to its module unless marked `pub`. A `pub opaque type` exports its name but not its constructor or fields. On a refinement type the constructor is `R.of`: outside its module, `R.of(x)` and a literal at type `R` are both error type-opaque-construction-forbidden, and so is any other expression of the base type there, even one whose range is proved, so only the home module makes values of the type. An operand of an operator is read at the base type (section 12), so `s > 50` and `s + 1` are legal there, a literal included; a join or a list that mixes the type with its base reports type-opaque-construction-forbidden at the base value. A join or a list of two opaque refinements of one base, neither refining the other, has the base type and reports nothing; type-opaque-construction-forbidden falls where that value is then used at either refinement. A `pub` item's signature must not name a private type (name-private-type-exposed).
- **Prelude.** `Int Int8 Int16 Int32 UInt8 UInt16 UInt32 UInt64 Float Float32 Bool Char String Bytes Natural Positive Byte List Map Set Option Some None Result Ok Err Ordering Less Equal Greater Never Cancelled Timed Finished TimedOut Trap TrapKind Assertion Contract Todo OutOfMemory StackOverflow Overflow Io TaskScope Test Clock Net NetConnect NetListen Fs FsRead FsAdd Rand Env Proc Console ConsolePrint Log Foreign Group Task Sender Receiver Seq Data Json Show Ord Add Sub Mul` are in scope everywhere and cannot be redefined.
- **Entry point.** `pub fn main(io: Io, args: List<String>) -> Result<(), E>` in the root module. A root-module pub fn main of any other shape is error type-main-signature-invalid, once, at the first part that differs. In place of `Io`, the first parameter may have a `pub capability type` of this package (section 8). The runtime then passes only its parts, each with no limit beyond its type. `E` must implement `Show`.
- Every error type in the prelude and the standard library implements `Show`, `Cancelled` included. A union implements `Show` when each of its members does, so `main` may return `Result<(), task.Closed | Cancelled>`.

The manifest:

```text
[package]
name = "my_service"
version = "0.1.0"
edition = "2027"

[dependencies]                # handle = where the package comes from
billing = { path = "../billing" }
ledger = { git = "https://example.com/ledger.git", rev = "4f2a9c1" }

[grants]
foreign = ["ledger"]          # packages allowed to declare foreign functions

[protect]
paths = ["spec/**", "**/api.agli", "agl.toml", "agl.lock"]
```

`agl api` writes one `api.agli` per module, and removes one left in a directory that is no longer a module. It lists every `pub` item as a declaration with no body (the one exception is the body of an @deprecated function, section 5), in sorted order, with its contracts and error sets. Each function also gets up to three derived lines: `reaches`, the capability and resource types among its parameters, counting a capability a parameter holds; `traps`, present when the function can trap; and `foreign`, present when it can reach foreign code. `agl api --check` writes nothing, and reports error package-interface-stale, package-interface-missing or package-interface-misplaced for each `api.agli` that is stale, missing, or not in a module; the fix is to run `agl api`. `agl api --diff <rev>` labels the change since a revision: major when a public item is removed or its declaration or derived lines change, minor when items are only added, and patch otherwise. Adding an @deprecated attribute counts as minor.

**Interface file format.** Each declaration has `agl fmt`'s layout of its header with the body left out, so editing a body never changes the file, except the body of an @deprecated function, which is shown (section 5). Its `///` doc comments are kept; other comments are dropped. Entries are sorted by name in byte order, types before functions. A type's `pub` members follow it in the notation of section 13 (`fn percent(self, …)`, `Money.usd(…)`, `Money.zero: Money`), then its `impl I for T` lines, when the interface and the type are both visible outside the module. A `pub opaque type` shows its header only, and a `pub let` shows no initializer. Foreign items print as written. Test files and `spec/` modules contribute nothing. Another module's items are named by its canonical qualifier (its package-wide alias, else its last segment), and union members are sorted by qualified name. The derived lines follow the written clauses in the order `reaches`, `traps`, `foreign`; `reaches` lists the section 8 capability types and any resource types, counting the capability a parameter holds, so a `rand.Secure` parameter reaches `Rand`, sorted together in byte order and separated by commas. A package's capability type is followed by the types of its parts in parentheses, in byte order with no repeats, as in `reaches ImportIo(FsAdd, FsRead, Log)`, so a part added to it changes the line of every function that takes it. A resource type is named without its type arguments (`stream.Reader`, `fs.File`, a package's `Upload`). The walk enters type arguments, a resource type's included, and tuples, but not function types or a package resource's fields: `r: stream.Reader<fs.File>` reaches `fs.File, stream.Reader`, and `f: fn(stream.Reader<fs.File>) -> Int` reaches nothing. A method of a resource type reaches that type through its receiver. After a module's entries comes a block headed wire, when the module uses a JSON codec at a type whose declaration the file does not print in full: a pub opaque type, or a private type. The block lists each such type once, sorted by name in byte order, with its fields or variants in declaration syntax, whether the codec is used through json.encode, json.decode or a Json bound settled in the module. A change to a wire entry counts as a change to a declaration, so agl api --diff labels it major.

A change to a protected path is reported by `agl oracle-diff`, so that a harness or CI can require human approval. The toolchain labels such changes; it does not block them.

**Loosened safeguards.** An agent that cannot meet a check can weaken the check instead, and every test then passes. So `agl oracle-diff <rev>` also compares the package with the revision and lists each change below, in private items as well as public ones, with its place and the text before and after.

| Safeguard | Listed when |
| --- | --- |
| `ensures`, on a function or a record | A clause is removed or changed |
| `requires` | A clause is added, removed or changed. A new one shrinks the inputs the function answers for, and the inputs its contract test may use |
| Refinement | The type accepts a value it did not accept before, or a parameter, field or result moves from a refined type to one that accepts more |
| How a contract is backed (section 12) | A clause moves to a weaker status |
| Tests | A test, a law or a documentation example is removed, or a check inside one is removed or has its arguments changed |
| Access of a function (section 8) | Its parameters reach a capability type they did not reach before, directly or as a part, as when `FsRead` becomes `Fs`. `Clock`, `Log`, `TaskScope` and a move to a narrower type are not listed, and neither is a new function |
| Capability type | It gains a part, or a part moves to a type that grants more. It is listed once, with the functions that take it |
| Narrowing | A call from section 8’s narrowing table is removed, or its argument changes |
| Trust in C | A `foreign fn` gains `@trusted_pure`, or is added with it |

1. The command does not judge whether a changed clause is weaker. It lists every change to one, and leaves that to the person. Adding an `ensures` clause or a test is never listed.
2. Removing an item lists the clauses and tests that go with it. An item that only moved or was renamed, with the same signature, clauses and body, is not listed.
3. The exit status is 1 when anything is listed, a protected path included, and 0 when nothing is.
4. A listed change needs a person’s approval. The toolchain does not record approvals and no file in the package can grant one, since an agent could write it. The harness or CI holds the change until the person has answered.
