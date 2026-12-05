# 041: Streams, resources without capabilities, and the retyped I/O std

**Implements:** DOC-SPEC (rev 405) 3 (the prelude: `Sender`, `Receiver`), 8 (Purity; Handles and
resources), 10 (Resources rules 1 and 6, as far as type arguments go), 11 (the `Io`, `Group`,
`Task`, `std.task`, `Sender`, `Receiver`, `Locked` listing, `Timed`), 13 (`std.time` with
`Clock.after`, Streams and `std.stream`, `std.fs`, `std.net`, `std.http` with the provisional
streaming calls), 14 (`agl api`'s `reaches`). **Pitfalls:** IMP-23, W-2, W-14.
**Picks up:** #172 (STD-1g). **Status:** reviewed (spec rev 405)

## Scope

| In | Out (owner) |
| --- | --- |
| New `std/stream.agli`: `Source`, `Sink`, `Error`, `Reader<S>`, `Writer<K> requires finish`, `Boxed`, `Memory`, `Reader.over`, `Reader.sized`, `Writer.over`, `stream.memory`, every `Reader` and `Writer` method | Running any of it (#175, STD-1d4) |
| `std.fs`: `File` implements `Source` and `Sink`; `open` and `create` return `stream.Reader<File>` and `stream.Writer<File>`; `File`'s old methods go | Self-release, E0500 only for `requires`, E0503, E0504, `defer` semantics (#173, RS-2) |
| `std.net`: `Incoming`, `Outgoing`, `Conn.split`, `Conn.reader`, `Listener.accept(self)`; `Conn`'s `read`, `read_into`, `write`, `close` and `Listener.close` go | `select` typing, E0620–E0623 (#174, SEL-1) |
| `std.http` streaming bodies (provisional): `ResponseHead`, `Body`, `Responder`, `fetch`, `upload`, `serve_streams`, `Responder.start` | Running tasks, channels, timers (#157), the network (#159) |
| `Io.shielded`; `Group.lines`, `Group.chunks`; `Task.join(take self) -> T`; `Clock.after`; `Sender` and `Receiver` move to the prelude | Bounds on a written std type's arguments (`stream.Reader<Int>` in an annotation): deferred issue |
| Std interfaces: `Source` and `Sink` usable as bounds and implementable by a package | Purity checks (E0720 contracts, constant initializers): no purity predicate exists yet |
| | E0421 on a literal that uses a surrounding resource (rule 7): still fires, so §10's `io.shielded(…, fn(inner) { tx.rollback().ok() })` stays rejected (#173; `check/1188`) |
| | E0500 on a `Listener`, `Memory`, `Incoming` or `Body` kept to scope end: no finishing method exists, so `let l = io.net.listen(…)?; let c = l.accept()?` is E0500 until self-release (#173) |
| | Rule 8, a `let` binding calling a `mut self` method (`r.fill(…)` on a `let` reader is E0400): #173. The cases call `fill` through a `mut` parameter |
| Resources as type arguments where rule 6 and §13's generic stream code need them (below) | |
| Arity of std generic types (`stream.Reader` with no argument is E0200, GN-7) | |
| `reaches` lists resource types | |
| Migrating every case and test that used the old `File`/`Conn`/`Listener` methods, `task.Sender`/`task.Receiver`, or `t.join()?` on a non-`Result` | |

**Since design 043 (#173):** the rows owned by #173 are done there (self-release, E0500 only for `requires`, E0504, `defer`, rule 7 literals, rule 8). SL-35 is superseded, and checking the generic bodies of resource types is #194.

## Design

**Std text.** `stream.agli` transcribes §13's block. Changes elsewhere follow the rev 405 listing:
`fs.agli` (`impl stream.Source for File`, `impl stream.Sink for File`, the two new results, no
`impl File` block), `net.agli`, `http.agli`, `io.agli` (`shielded`, `lines`, `chunks`,
`join(take self) -> T`), `time.agli` (`after`), `task.agli` (no `Sender`/`Receiver` types; their
`impl` headers stay, now naming prelude types). `Timed` is already a prelude sum.

**Std interfaces (SL-28).** Lowering accepts `pub interface Name { fn … }` in a module file.
- Each interface's functions are lowered as signatures with `Self` as a fresh parameter. They are
  kept in `StdSigs::ifaces[(module, name)]`, in declaration order.
- `Def::Std(m, n)` is an interface when that table has it. These hooks answer for it:
  `Env::is_iface`, `iface_member`, `iface_arity` (0), `union_callable`, and
  `impls::declared`.
- `bound_def` resolves a qualified bound through `Target::Std`: `S: stream.Source` in a package.
- In std text, a bound or an `impl I for T` line may name a std interface, unqualified in its own
  module (`S: Source`) and qualified elsewhere (`impl stream.Source for File`,
  `S: stream.Source` in `io.agli`).
- `impls` keys become `Def`, so a std type's impl list (SL-21) holds both kinds. A std type with
  impl lines has exactly those: `File` is `Source` and `Sink` and nothing else.
  `Reader`, `Memory`, `Incoming`, `http.Body`: `Source`. `Writer`, `Outgoing`: `Sink`.
  `Boxed`: both (SL-33).
- **Methods through an impl line.** Each function of a listed std interface becomes a member of
  the type, with `Self` replaced by the type and its own parameters (SL-24 already lets impl
  methods through a sealed listing). So `reader.fill(mut buf, max: 8)` and `file.drain(d)` type.
  A listed member of the same name wins: `Writer.finish` is its own listing's.
- A package `impl stream.Source for Decoder { fn fill(…) }` is checked for conformance the way a
  package interface's impl is: a missing `fill` or an extra function is reported. `Decoder`
  then meets `S: stream.Source` through `by_impl`.

**Resources as type arguments (SL-29).** E0422 today fires on any resource type argument other
than `Option`'s or `Result`'s. Rule 6 allows "the type argument of another resource type", where
it is treated as a field, and §13's generic stream code needs that for functions too. Allowed now:
1. A written type whose head is a resource type, std or package, may take a resource argument:
   `stream.Reader<fs.File>`, a package's `Wrap<fs.File>`. `holds_resource` is unchanged: the outer
   type is a resource anyway. A resource type's constructor (`Wrap(r)`) likewise.
   A package head counts only when it is a record or newtype whose fields and methods use each
   parameter only inside a std resource head's arguments: `Cell<T> = { x: T }` and
   `Bag<T> = { items: List<T> }` could copy or store a resource, so their arguments stay E0422
   until #173 checks generic bodies (code review).
2. A call's type argument may be a resource when its parameter belongs to a resource type's impl
   header (`Reader.over(source: take S)`, already exempt as an impl's), or when every use of the
   parameter in the callee's signature, receiver and result included, is inside a resource
   head's arguments: `count_lines<S: stream.Source>(source: stream.Reader<S>)`,
   `Group.lines<S>`, `Reader.copy_to<K: Sink>`, `http.upload<S>`. There the resource is a field
   of the reader it is an argument to, and nothing else can copy or store it.

`fn dup<T>(x: take T)`, `fn two<S: stream.Source>(s: take S) -> (S, S)` and
`fn keep<S: stream.Source>(s: take S) -> List<S>` called with a resource stay E0422 (the bare `S`
could be copied or stored), and so does `List<fs.File>`. #173's other E0422 rules stay as they
are: `var`, a plain record's field, messages. Point 1 is the "type argument of a resource type"
bullet of #173, done here; #173 is told so.

**`reaches` (SL-30).** `api/mod.rs` already reads each parameter's written type. It now walks that
type. Every head that is a resource type is listed, named as the interface file names it
(`stream.Reader`, `fs.File`, a package's `Upload`), with no type arguments. The walk goes through
every type argument, the arguments of a resource head included, and through tuples. It does not
go into function types.
- So `r: stream.Reader<fs.File>` reaches `fs.File, stream.Reader`.
- `o: Option<Upload>` reaches `Upload`.
- A method of a resource type reaches that type through its receiver.

The resource check is by name: a package type whose declaration has `resource`, or a
`foreign resource type`, or a std resource (`STD_RESOURCES`). Entries are sorted in byte order,
capabilities and resources together, as today.

**Arity.** Each std type declaration records its parameter count, and `Env::arity` answers for
`Def::Std`. So `stream.Reader` with no argument gets the E0200 of GN-7, and so does
`task.Locked<Int, Int>`.

**Prelude `Sender` and `Receiver` (SL-31).** §3 rev 405 lists both in the prelude, and §11 calls
them prelude types the compiler knows. This reverses EX-7.
- They join `PRELUDE_TYPES` and `PRELUDE_ARITY` (1 each), and `PRELUDE_OWNERS`.
- They leave `std.task`'s `types`, so `task.Sender` is E0199. `Locked` stays in `std.task`.
- `STD_HANDLES` keeps the names, and its `Data`/linearity answers move to the prelude arm.

**Run time (SL-34).** `stream.agli` is a run file whose every member is in `NOT_BUILT`.
- `NOT_BUILT` gains:
  - `stream` (`memory`), and `Reader` and `Writer` (all of their members, `over`/`sized` included);
  - `Fs.open` and `Fs.create`;
  - `Io.shielded`, `Group.lines` and `Group.chunks`, and `Clock.after`;
  - `Conn.split`, `Conn.reader` and `Listener.accept`;
  - `http.fetch`, `upload`, `serve_streams` and `Responder.start`.
- It loses `Conn.read`, `read_into`, `write` and `close`, and `Listener.close`.
- `fs.rs`'s `File` natives and `Value::File` go. #175 reworks the handles onto readers and
  writers. Until then, a test that opens a file fails as not built (`test/1017`), never passes.
  Today `create` writes the file at once, but an abandoned writer must not commit, so the old
  handle code would be wrong under the new types.

**Purity (SL-36).** The checker has no purity predicate. Contracts (E0720), laws, refinements and
constant initializers are not checked for purity yet, and `Seq`'s function parameters are pure by
their types. So the only observable part of "a resource parameter makes a function impure" is the
`reaches` line. The predicate lands with E0720.

## Errors and recovery

No new code. Existing paths report the new shapes, one per root cause:
- E0199 for a removed member (`file.read(fs, max: 4)`, `conn.write(net, d)`, `task.Sender<Int>`).
- E0200 for a wrong argument (`listener.accept(net)`, which now has one argument too many) and
  for arity.
- E0320 for `t.join()?` when `T` is not a `Result`.
- E0240 for an unmet std-interface bound (`Reader.over(take 5)`), and E0200 where the argument's own type is wrong (`g.lines(take n)`).
- The conformance errors that package impls already get, for an `impl stream.Source` that lacks
  `fill`.

A call that fails keeps its signature's result (SL-12).

**Linearity until #173 (SL-35).** `linear.rs` still asks every resource to be finished. So:
- A reader is closed with `r.close()` and a writer with `w.finish()?`.
- A `Listener`, `Memory`, `Incoming` or `Body` has no finishing method. It can only be given away
  (`net.serve(io, take l, h)`, `Reader.over(take m)`), and is otherwise E0500.
- `defer` stays not built, as design 039 left it.

The accepting cases finish explicitly. The spec's `copy_file`, with a reader that releases itself,
is #173's accepting case.

## Spec gaps

1. **SL-28** Std interfaces, and methods through a std type's impl lines: above.
2. **SL-29** Resource type arguments (#183, ruled as built at rev 412). Rule 6 says "a type argument of anything else" is E0422.
   §13's `count_lines<S: stream.Source>` instantiates a function's parameter with a resource.
   Read as above. Sent for ruling, since #173 revises E0422.
3. **SL-30** (#184, ruled as built at rev 412) `reaches` with resources: heads only, the walk, and the receiver. The spec says
   "resource types" and does not say how a generic one is written. The walk follows the written
   signature's type arguments and not a package resource's fields: `r: stream.Reader<fs.File>`
   reaches `fs.File`, while `u: Upload` with `out: stream.Writer<fs.File>` reaches `Upload` only,
   since the line is read from the signature. Sent for ruling.
4. **SL-31** `Sender` and `Receiver` are prelude types (§3, §11 rev 405). EX-7 is superseded.
5. **SL-32** (#185, ruled at rev 412) The streaming record is `http.ResponseHead`, with its
   ordinary constructor; `http.Head` is only `Method`'s variant.
6. **E0154 does not apply to std.** §13's listings refer to each other in cycles (`stream.Error`
   names `fs.Error`, `Fs.open` names `stream.Reader`; likewise `net`). Std text is lowered by
   name, not imported, so no cycle check runs on it.
7. **SL-33** `Boxed` implements both `Source` and `Sink`. `Reader<Boxed>` and `Writer<Boxed>`
   need it.
8. **SL-34** Run time: above.
9. **SL-35** Linearity until #173: above.
10. **SL-36** Purity: above.
11. **SL-17** is superseded: `Listener.accept(self)` takes no capability, and `close` is gone.
12. **SL-26** is superseded in part: `Task.join(take self) -> T` (rev 405) no longer returns
    `Cancelled`. An unused `t.join()` is E0330 only when `T` is not `()`.
13. **SL-37** **`requires` in std text.** The clause parses (design 039) and is not lowered. A unit test
    asserts that each name in a `requires` clause is a `take self` member of its type, the std
    side of E0504.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0081-streams` | accepts | open/read_line/read_into/close; create/write/write_string/flush/finish; `stream.memory` + `Reader.over`; `read_exact`, `read_until(10, max:)`, `read_all`, `peek`, `copy_to`; `boxed()`; `count_lines<S: stream.Source>(r: stream.Reader<S>)` called with a file reader; `find_cause` on `stream.Error`; `r.fill(mut b, max: 8)` on a `mut` reader parameter, through the impl line |
| `check/0082-stream-own-source` | accepts | a package `resource type Upper = { inner: stream.Reader<fs.File> }` with `impl stream.Source for Upper { fn fill(mut self, …) }`, then `Reader.over(take u)`; a package sink; `resource type Wrap<S: stream.Source>` built as `Wrap<fs.File>` |
| `check/0083-net-http-streams` | accepts | `conn.split()`, `conn.reader()`, `listener.accept()`, `net.serve`, `http.fetch`, `http.upload`, `http.serve_streams` with `responder.start(head)` (SL-32) |
| `check/0084-io-concurrency-listing` | accepts | `io.shielded`, `g.lines(take r)`, `g.chunks(take r, max: 8)`, `io.clock.after(span)` as a `Receiver<time.Instant>`, `t.join()` giving `T`, `Sender<Int>`/`Receiver<Int>` unqualified, `task.each` |
| `check/1198-removed-io-members` | rejects | E0200: `r.read(files, max: 4)` (an argument too many), `listener.accept(n)`, `stream.Reader` with no argument, `task.Locked<Int, Int>`; E0199: `conn.write(n, d)`, `task.Receiver<Int>` |
| `check/1199-stream-bounds` | rejects | E0240: `Reader.over(take 5)`, reported once though the reader is used again; E0200: `g.lines(take n)` and `count` given an `Int`; E0230: an `impl stream.Source` with no `fill`, and one with an extra function |
| `check/1200-stream-type-args` | rejects | E0422 kept: `List<stream.Reader<fs.File>>`, `dup(take r)`, `two(take r)` and `keep(take r)` with a bare bounded `S`, a plain record field `stream.Writer<fs.File>` |
| `check/1202-std-iface-coherence` | rejects | E0231: a package's `impl stream.Source for fs.File` and `impl stream.Source for Int` |
| `check/1203-prelude-handles` | rejects | E0196: `type Sender = …`; E0250: `==` on `Receiver<Int>` (a handle is not Data) |
| `check/1201-join-result` | rejects | E0320: `t.join()?` when `T` is `Int`; E0330 for an unused `t.join()` of an `Int` task, none for a `()` task |
| `api/0016-reaches-resources` | `agl api` | `reaches` for a `stream.Reader<fs.File>` parameter, an `Option<Upload>`, a resource receiver, a `rand.Secure`, a mix with `Fs` (SL-30) |
| `test/1017-streams-not-built` | `agl test` | `files.open(p)`, `stream.memory(b)` and `io.clock.after(s)` each fail as not built |
| existing | — | `check/0028`, `0039`, `0060`, `0072`, `0074`, `0012`, `1055`, `1184`, `1186`, `1187`, `1188`, `1192`, `1193`, `examples/024`, `test/0018`, `test/0021`: moved to the new members, or to not built; `api` cases blessed when a reaches line changes |
| unit tests | — | every file lowers; std interfaces and impl lines; `requires` names are `take self` members; `STD_RESOURCES` equals the declared resource types; SL-4's bounded list gains the stream members |

Deferred: bounds on a written std type's arguments (#186), and the repeated E0240 through one header (#187). Rulings asked
and given at DOC-SPEC rev 412: SL-29 (#183), SL-30 (#184), SL-32 (#185).

## Review

- spec-reviewer (design): fix-then-ship. BLOCKER: SL-29's "any bounded parameter" let
  `two<S: stream.Source>(s: take S) -> (S, S)` copy a reader; narrowed to "every use inside a
  resource head" (`check/1200`). MAJORs folded in: rule 8 left to #173 (the cases use a `mut`
  parameter), #173 told that point 1 is done here and a package `Wrap<fs.File>` case added,
  SL-31 pinned (`check/1203`) with EX-7 and N-23 rewritten, coherence pinned (`check/1202`).
  MINORs folded in: SL-32's rejected input, SL-30's field-walk reason, `check/1198`'s E0200,
  `impl<S: Source> Source for Reader<S>`, the two #173 behaviours under Out, E0154 and std.
  Not taken: cutting SL-30 or std arity to a later slice, since the issue lists both.
- spec-reviewer (review round 2, 262f961): ship; a nested package wrapper pinned in `check/1200` for #183.
- spec-reviewer (review, ddee4e9): fix-then-ship. BLOCKER: a package resource type holding its
  argument bare or in a `List`, or giving it out through a method, could copy a resource;
  SL-29's exemption now counts a package head only when its fields and methods keep each
  parameter inside a std resource head (`check/1200`). BLOCKER: `stream.Source.fill(…)` was
  untyped; it is now E0199 with the receiver fix, E0199 for an unknown member, and E0240 for a
  type without the impl line (`check/1204`). MAJOR: SL-32's recorded rejection is not built;
  the record now says so (#185, #149). MAJOR: both rejecting cases added. MINOR: `test/1017`
  calls `Clock.after` alone.
- rust-reviewer (review, ddee4e9): ship. MINORs: the `std_lib` type flag is opacity, not
  resource-ness, so no check was added; a dependency package's resources wait for #62; the
  SM-10 view cases are listed on #175 to come back; the `task.Receiver` E0199 hint is left as is.
