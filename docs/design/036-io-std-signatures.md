# 036: I/O std and capability signatures

**Implements:** DOC-SPEC 13 ("Time and JSON", "Files and network", "Other capabilities and test
controls", "Platform.", "Foreign types"), 11 (the `Io`, `Group`, `Task` and `std.task` listing),
8 (the capability table, second-class values), 10 (resources). **Pitfalls:** IMP-23, W-14.
**Picks up:** #50 (STD-1b, the checker half of build step 5), #74 (FL-13, `Task.join`/`cancel`).
**Status:** reviewed (spec rev 317)

## Scope

Calls into `std.time`, `std.json`, `std.task`, `std.testing`, `std.env`, `std.fs`, `std.net`,
`std.http`, `std.proc` and `std.c`, the methods of the capabilities (`Io`, `Group`, `Task`,
`Clock`, `Fs`, `Net`, `Rand`, `Env`, `Proc`, `Console`, `Log`), of the std resources (`fs.File`,
`net.Conn`, `net.Listener`), of the handles (`task.Sender`, `task.Receiver`, `task.Locked`) and of
`time.Duration`, `time.Instant` and `c.Str` are typed from the spec. The capability accessors
(`io.fs`, `io.clock`, …, `g.io`) are typed fields. `std.env` becomes a closed module (`Platform`,
`Os`, `Arch`), and `testing.platform` joins `std.testing`.

So, with no new code, these fire through existing paths:
- E0330: `files.write_string(p, content: c)` as a statement.
- E0320/E0200: `json.parse(t)?` in a function whose error set lacks `json.Error`.
- E0440/E0441: `var c = io.clock`, a closure capturing `let c = io.clock` (`check/1146`, `1149`).
- E0500/E0503: a `take self` method of `resource type Upload = { file: fs.File, … }` that does not
  close `self.file` (`check/0028` gains `done(take self, fs: Fs)` that closes it).
- E0440/E0422: a capability or resource as a channel message. A message is judged at the
  channel's type argument (SL-22): `task.channel<Clock>(io, capacity: 1)` is E0440 there and
  `task.channel<fs.File>(…)` E0422. `T` is not inferred from a later `tx.send`, so
  `let (tx, rx) = task.channel(io, capacity: 1)` is E0210 (T-9), as `examples/023` writes it.
- E0501: a second `t.join()` on a `Task` (#74), since `join(take self)` now consumes it.
- E0420 through a std method (`xs.push(k)` in a closure) already works since design 027; this slice
  only adds the accepting and rejecting cases the #50 comment asked for.

Not in scope:
- **Running any of it** (simulated `Io`, the `std.testing` runtime): the next slice. Lowering keeps
  every call on these owners and modules not-built.
- **Std type bodies** (SL-19): fields of std records (`entry.size`, `resp.status`, `p.os`), std
  constructors and patterns (`fs.NotFound(p)`, `env.Linux`), and exhaustiveness of a `match` on
  `env.Os`. The text is written into the `.agli` files, but only the names are lowered. New
  `deferred` issue.
- **`std.sql`'s listing** (SL-20): DOC-SPEC 13 marks it provisional and lists no function, so the
  module stays open (T-17, N-23). The bypass #50 names is closed narrowly instead: an `Unknown`
  value of an unmodelled std member where a `sql.Statement` is expected (`run(sql.raw(…))`, or a
  name bound to one) is E0910, since no std function is known to return a statement. A member
  already reported inside the expression (`sql.Statement(name)`, E0197) is the root cause and
  gets no E0910.
- `std.service` (provisional, no listing).

## Design

**Files.** New `crates/agl-check/std/` files, section 13 nearly verbatim: `io.agli` (no module:
`Io`, `Group`, `Task`, `Console`, `Rand`, `Log`), `time.agli` (`Duration`, `Instant`, `Clock`),
`json.agli`, `task.agli` (`Sender`, `Receiver`, `Locked`), `fs.agli` (`Fs`, `File`), `net.agli`
(`Net`, `Conn`, `Listener`), `http.agli`, `proc.agli` (`Proc`), `env.agli` (`Env`),
`testing.agli`, `c.agli`. A capability's methods sit in the file of the module its listing is under,
so `Duration`, `Error` and `Output` resolve unqualified as the listing reads them.

**Lowering (`types/std_sigs.rs`).**
- **Members vs functions (SL-16).** `pub fn` is a module function and ends the current header;
  a bodiless `fn` is a member of the current `impl` header (in a module file too). A `pub type`
  item ends the header. The prelude file keeps its rules.
- **Owners.** `Owner` gains the capability heads (`Prelude("Io")`, …, `Prelude("Task")`) and
  `Std(module, type)` for the std types above. `Owner::of` maps `Ty::Named(Def::Std(m, n))` to
  `Std(m, n)` when the table has members for it. `AssocSig` (`Str.of(…)`) resolves its owner in
  the file's module.
- **Type names.** In a module file, an unqualified name of that module's `std_lib::MODULES` types
  is `Def::Std(module, name)`; `m.Name` is `Def::Std(m, Name)` when `m` lists `Name` (no import
  needed in std text); anything else is the prelude or a type parameter, as today. A name that
  resolves to nothing sets `unknown`, which the unit test forbids.
- **Unions.** `UnionType` lowers through `Ty::union`, as `Env::lower` does, so
  `Result<(), Error | Cancelled>` is the same type a package writes.
- **Function-type modes.** `fn(Io, take Conn) -> ()` and `fn(mut T) -> R` keep their modes, read
  as `Env::lower` reads them.
- **Type declarations.** `pub type`, `pub resource type`, `pub opaque type` lines are checked by
  name against `std_lib::MODULES` (a unit test asserts each module's declared types equal its
  `types` list, and `STD_RESOURCES` equals the `resource` ones). Refinement bases
  (`net.Port`, `http.Status`: `Int`) are kept in a `bases` table that `Env::refinement_base`
  reads, replacing the hard-coded `net.Port` arm, so `http.text(200, "ok")` passes (E0700,
  refinement narrowing, is not built in the checker yet, so `http.text(600, "x")` stays silent).
  `c.Size` is a newtype, not a refinement, so it has no base
  (`fn f(n: UInt64) -> c.Size { n }` stays E0200), and `std_lib` gains its constructor `Size`/1.
  Bodies (fields, variants) are not lowered (SL-19).
- **Impl lines (SL-21).** An `impl Ord for Duration` line records that a std type implements a
  prelude interface. A std type with such lines has exactly those: `Env::implements` answers
  `Yes`/`No` from them, and the operators route `Def::Std` through the interface path, so
  `d1 + d2`, `a < b` and `f"{d}"` pass and `instant + span` (one E0200, no second one for the
  operand) and `f"{instant}"` (E0240) are rejected. `Duration`: `Ord`, `Add`, `Sub`, `Show`;
  `Instant`: `Ord`. Other std types answer `Unknown` as today. `Data` is not listed: it comes
  from the type's contents (`is_data`), as for package types.
- **Not-built marker.** Files after the pure five are typed but not run: their members are left
  out of `agl_check::std_members()` (so `std_natives` still pins the pure listing to the natives),
  and lowering reports a call of one as not built ("step 5").

**Accessors (SL-15).** A Rust table, as `Test.io` (`test_member`) is: `Io`'s `clock`, `net`, `fs`,
`rand`, `env`, `proc`, `console`, `log` and `Group`'s `io` are `Found::Field` of the capability
type; `io.clock()` is `Found::FieldCall` (the existing E0199 wording). `io.group(body)` is a method
(section 11). Membership: `Io` and `Group` and every other new owner stay open (SL-6, #100), so an
unlisted name stays `Unknown`.

**`std_lib::MODULES`.** Adds `env` (closed; types `Platform`, `Os`, `Arch`; ctors `Platform`/2,
`Linux`, `MacOs`, `Windows`, `X64`, `Arm64`) and `platform` to `testing`'s values.
`closed_members_match_the_embedded_files` keeps values and files in step for every closed module
with a file.

**Closures (two fixes the new signatures surface).**
- A lambda parameter written `mut` or `take` keeps that mode in the closure's type (SL-23), so
  `cell.with(io, fn(mut state) { … })` (DOC-SPEC 11, `examples/027`) fits `fn(mut T) -> R`.
- One root cause, one E0440: `io.group(fn(g) { g })` is reported at the closure (it returns a
  capability), not again at `group`'s type argument `T`, which that closure's result decides.

## Errors and recovery

No new code. The paths above report; each call site gives one diagnostic, and a failed call keeps
its signature's result (SL-12). Calls the checker could not see before now report spec-true errors
in existing cases and examples; each such case is fixed in its source if the spec agrees, never
blessed blind.

## Spec gaps (decisions SL-15 to SL-21)

1. **SL-15 Accessors.** Section 8's "Obtained from" column is the only listing of `io.fs` …
   `io.log` and `g.io`; they are fields, not methods (`io.clock` with no call). Modelled as typed
   fields of the opaque capability types.
2. **SL-16 Member lines in module files.** `pub fn` is the module's, `fn` the preceding header's,
   as section 13 itself writes them.
3. **SL-17 `Listener`.** "Listener has accept(self, net: Net) and close" gives no results. Read as
   `accept(self, net: Net) -> Result<Conn, Error | Cancelled>` and `close(take self, net: Net) ->
   Result<(), Error | Cancelled>`, as `Conn`'s. Ruled so (#150, rev 324).
4. **SL-18 `Log`'s prose line.** "debug, info, warn, error, each with a _with form": eight methods,
   each shaped as `info` and `info_with`.
5. **SL-19 Std type bodies** stay unlowered (above); fields, constructors, patterns and `Os`/`Arch`
   exhaustiveness stay as today (`Unknown`, no exhaustiveness report). `deferred` issue.
6. **SL-20 `std.sql`** has no listing, so nothing is typed and the module stays open (T-17).
7. **SL-21 Impls written as comments** (`// implements Ord, Add, Sub and Show`) become
   `impl … for …` lines, and they close that type's impl list. `Rand.int`'s "requires
   low <= high" is a run-time precondition and is not checked.
8. **SL-22 A channel message** is judged at the channel's type argument, written or inferred from
   `task.channel`'s own arguments; a later `send` does not decide it (T-9). Settles FL-5's and
   FL-11's "waits for #50".
9. **SL-23 A lambda's written parameter mode** is part of its type. A mode that differs from the
   expected one is that lambda's E0200 alone: no E0400 or E0503 on the parameter.
10. **SL-24 Closed std listings.** A capability, and a std type with no fields (no body, or
    variants only), has only its listing, its accessors and its impls' methods: anything else is
    E0199. Std records stay open until #149.
11. **SL-25, SL-26, SL-27** are spec questions the code review raised, transcribed as written and
    sent for ruling: `serve` handlers and convention 1 (#152), blocking task operations without
    `Cancelled` (#153), `Os`/`Arch` not canonical (#154).

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0072-io-std-calls` | accepts | DOC-SPEC 10's `copy_file` and `save`, 9's `count_or_zero` shape, 7's `drain` with `while let … recv(io)?`, `io.group`/`g.spawn`/`join`, `task.each`, `json.parse`/`encode`/`decode`, `time` arithmetic helpers, `http.text(200, …)`, `io.env.platform()`, `Listener.accept` (SL-17), `info_with` (SL-18), `cell.with(io, fn(mut s) { … })` |
| `check/0073-io-capabilities` | accepts | `let c = io.clock` passed on; `g.io`; `fs.dir("x").read_only()`; a closure taking the capability as a parameter |
| `check/0074-std-resources` | accepts | `Upload.done(take self, fs: Fs)` closing `self.file` (DOC-SPEC 10's `Upload`); `Option<fs.File>` propagated with `?` |
| `check/0075-captured-std-method` | accepts | a closure that pushes onto its own local list, and one that returns the new list |
| `check/0076-std-time-impls` | accepts | `d1 + d2`, `d1 - d2`, `a < b` on both types, `f"{d}"`, `c.Size(n)`; `entry.size`, `resp.status` stay silent (SL-19) |
| `check/0016-std-testing` | accepts (extended) | `testing.platform(io, …)` in a test file |
| `test/1003-not-built-yet` | `agl test` | a call of `json.encode` and of `Duration.to_ms` is not built (step 5) |
| `check/1183-io-std-mismatch` | rejects | E0200: wrong argument type to `files.read_string`, a missing label on `write_string`; E0320: `json.parse(t)?` in a function whose error set lacks `json.Error` |
| `check/1184-io-unused-result` | rejects | E0330: `files.write_string(p, content: c)` and `tx.send(io, m)` as statements |
| `check/1185-derived-capability` | rejects | E0440: `var c = io.clock`, `var f = io.fs`; E0441: a closure capturing `let c = io.clock` (extends 1146/1149's coverage); E0199 for `io.clock()`, advising to drop the call |
| `check/1186-std-resource-unfinished` | rejects | E0500: a `take self` method that does not close `self.file`; a `let file = files.create(p)?` never closed; E0503: `self.file.close(fs)` in a read-`self` method |
| `check/1187-channel-message` | rejects | E0440: `task.channel<Clock>`; E0422: `task.channel<fs.File>`; an annotated `(task.Sender<Clock>, task.Receiver<Clock>)` reports each written type argument where written; E0210: `let (tx, rx) = task.channel(io, capacity: 1)` |
| `check/1188-task-take` | rejects | E0501: a second `t.join()?` (#74); E0330: an unused `t.join()`, a `Result` (SL-26); `f.close(fs)?` then `f.write(fs, d)`; E0330: `g.spawn(f)` as a statement; E0331: `let _ = g.spawn(f)`, `let _ = files.remove(p)`; E0421: a spawn closure capturing an `fs.File`; one E0440 for `io.group(fn(g) { g })` |
| `check/1190-std-time-impls` | rejects | E0200: `instant + span` (one report), `span - instant` and `span - n` at the operand, unary `-span`, `span * span`; E0240: `f"{instant}"` |
| `check/1192-lambda-param-mode` | rejects | E0200 alone: `fn(mut x)` where `fn(Int) -> Int` is expected; `fn(n) { n = n + 1 }` for `Locked.with`; `fn(x, c) { finish(x, take c) }` for `net.serve` |
| `check/1193-std-closed-listing` | rejects | E0199: `d.to_millis()`, `io.sleep(…)`, `v.text()` on a `json.Value`, `f.flush()` on an `fs.File` (SL-24) |
| `check/1191-std-type-args` | rejects | E0210: `let o = json.decode(t)?`; E0250: `json.encode(xs.seq())`; E0910: `run(sql.raw("x"))` and a name bound to it, and kept beside the E0199 of `run(sql.raw(nope))` |
| `check/1189-captured-std-method` | rejects | E0420: `xs.push(k)` inside a closure on a captured `var` |
| `check/1166-std-closed-modules` | rejects (extended) | E0199: `env.nope()` |
| `check/1104-testing-outside-tests` | rejects (extended) | E0820: `testing.platform(io, p)` in `src/` |
| existing cases | — | `0028` replaces `todo` with a real close. Spec-true fallout, sources kept on intent: `1112`, `1115`, `1117` call `.to_ms()` on `time.ms(…)` (now a `Duration`); `1057` keeps its "review on an `Unknown` value" with `sql.raw` (json is typed now); `1053`'s E0320 names `Result`; `1010` lists `std.env`. After review: `0017` loses `-d` on a `Duration` (now 1190's); `0060`'s `fs.File` closes for real; `1060` and `1125` take their unmodelled results from `http.Response` (`json.Value` is closed now); `1055`'s E0331 on a task says `join` or `cancel` |
| unit tests | — | every file parses and lowers with no unresolved name; declared std types equal `MODULES`' and `STD_RESOURCES`; SL-4 bounded-member list gains `json.encode`, `json.decode`, `http.json`; E0310/E0311 hold in the new text |

Deferred: std type bodies and `Os`/`Arch` exhaustiveness (SL-19, #149). Rulings asked: SL-17
(#150), SL-25 (#152), SL-26 (#153), SL-27 (#154). #151 (the doubled lambda-mode report) is fixed
here.
Decisions restated: FL-13 (Task methods are modelled; #74 closed by this slice).

## Review

- spec-reviewer (design): fix-then-ship. Six MAJORs, folded in before cases:
  - channel messages are judged at the type argument (SL-22);
  - `c.Size` is a newtype with no base, and gets its constructor;
  - one E0440 for a closure result;
  - `Duration`/`Instant` impls (SL-21);
  - E0210/E0250 cases;
  - the `sql.raw` bypass is closed narrowly (SL-20).

  MINORs folded in: the case list, E0320 pinned, FL-13 restated, the old SL-21 dropped.
- rust-reviewer (review, 23befb1): fix-then-ship. Fixed before the spec review returned: the
  lambda-result variable kept out of the second-class check, `fn_type_shape` shared by both
  lowerings, `param_mode` in one place, E0910 only for open modules. One MINOR deferred (#151),
  since fixed with spec MAJOR 2.
- spec-reviewer (review, 23befb1): fix-then-ship. Seven MAJORs fixed in the slice's commit:
  - a std type's `-` and `*` check the other operand;
  - one report for a lambda mode mismatch (SL-23, case 1192);
  - SL-23's rejecting case;
  - closed std listings (SL-24, case 1193);
  - `io.clock()` advice;
  - no unary `-` on `Duration` (DOC-SPEC 6's table);
  - E0910 suppressed only by an error in the callee.

  MINORs: the task advice in E0330/E0331 and the SL-16 and FL-13 wording are fixed. Three spec
  questions went to rulings: #152, #153 and #154.
- spec-reviewer (review round 2, bae520f): fix-then-ship. One MAJOR, an accepting case for a
  package's own interface impl on a closed std type or capability, added to `0076`; SL-24
  reworded to match.
- Rulings folded in after the PR opened (DOC-SPEC rev 324): SL-17 (#150), SL-25 (#152; `0072`
  now serves through `http.serve` and `net.serve` handlers that take `Io`) and SL-27 (#154) are
  ruled as read. SL-26 (#153) is ruled for `join`, which now returns `Result<T, Cancelled>`
  (`0072`, `0073`, `1188` updated), and for `Sender.close`, which is not blocking. At rev 326 `cancel` is ruled not blocking
  too (it sets the cancellation flag and returns), so `cancel(take self)` stands as written. TL-10 and CN-1 are ruled as built (#146).
