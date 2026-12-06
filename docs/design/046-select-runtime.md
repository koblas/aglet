# 046: Select, `Group.lines` and `Group.chunks` at run time

**Implements:** DOC-SPEC (rev 425) 11 ("Select" rules 1–8 and the paragraph after them;
"Timers are channels"; "Blocking I/O goes behind a channel"; "Scheduling": a select is a switch
point), 12 (the seeded choice), 16 (the buffer sizes of `lines` and `chunks`, left open).
**Pitfalls:** IMP-16, IMP-17, IMP-20. **Invariants:** INV-2, INV-6, INV-10. **Issues:** #207
(part B of #157; `Fixes #157`). **Status:** built

## Scope

| In | Out |
| --- | --- |
| `select` lowered to a new IR node and run as one request to the scheduler: guards, entry evaluation, the seeded choice among ready arms, waiting on several channels, `else`, `Err(Cancelled)` | `--explore` (#208); E0624 guard purity (#200, a checker rule) |
| `Group.lines`, `Group.chunks`: a task of the group pumping a `stream.Reader` into a bounded channel | The network sources the §11 example reads (#159) |
| `test/1016-stream-maker-not-built` loses `select`, `lines`, `chunks`; it keeps the stream maker as a value (#201) | |

## Design

**IR** (`agl-ir`):

```rust
Expr::Select { arms: Vec<SelectArm>, els: Option<Box<Expr>>, loc: Loc }
pub struct SelectArm {
    pub guard: Option<Expr>,
    pub chan: Expr,              // the Receiver or Sender
    pub io: Expr,                // the capability argument
    pub message: Option<Expr>,   // Some for a `send` arm
    pub pat: Pat,                // the arm's name or `_`
    pub body: Expr,
}
```

**Lowering** (`lower/body.rs`, `select_expr`). Each `SelectArm` is decoded by the checker's own
`select::arm_parts` (made `pub(crate)`), so there is one decoder (design 042's review). The channel expression, parentheses stripped, is lowered
as an ordinary call; the checker has already proved (E0620) that it is a std `Receiver.recv` or
`Sender.send`, so the result is an `Expr::Std` whose arguments are the receiver, the `io` and, for
`send`, the message. Those are taken apart into `chan`, `io`, `message`. Anything else lowers the
whole select to `Expr::Unsupported` with an internal-error message (it cannot happen on checked
input). `SelectElse` gives `els`.

**Evaluation** (`agl-interp`, a new `natives/select.rs` holding `Interp::select`):

1. **Entry (rule 3, 4).** For each arm in written order: evaluate the guard, if any; a false guard
   makes the arm *off* and nothing else of it runs. Otherwise evaluate `chan`, `io`, then
   `message`, and keep the candidate `{ chan id, send, scope of io, the handle, message, arm }`.
   The handle is held until the select ends, so a timer made in an arm stays live while it waits. A trap or a
   flow out of any of these leaves the select as it would leave any expression.
2. **Switch.** The select is one switch point (TK-2), whatever follows: `switch(Wait::Io, …)`,
   one decision drawn before any effect, as `recv` and `send` do.
3. **Every arm off (rule 7).** Evaluate `els` and give `Ok(value)`, even in a cancelled scope:
   no channel operation is made (TK-22).
4. **Loop (TK-5).** Cancellation first: if the scope of any live arm's `io` is cancelled, the
   select is `Err(Cancelled)` and no arm runs (rule 8; TK-17). Then the ready arms, in written
   order: a `recv` arm whose channel `recv_ready`, a `send` arm whose channel `send_ready`. With
   none, the task blocks on `Wait::Select` and the loop runs again when it wakes. With one, it is
   chosen; with two or more, **one `index(n)` draw from the scheduler's stream** picks among them
   (rule 6; TK-16).
5. **The chosen operation (rule 1, 5)** is made exactly as on its own, minus the cancellation that
   step 4 already checked: `recv` pops a message (`Some(m)`) or gives `None` once closed and
   drained; `send` gives `Err(Closed)` when closed or no `Receiver` is left, else pushes and gives
   `Ok(())`. Its value binds the arm's pattern, the body runs, the pattern's slots are released
   when it ends (TK-10, as a `match` arm), and the select is `Ok(body)`. A `break`, `continue`,
   `return` or failure in the body leaves through the select. The candidates not chosen are
   dropped at the select's end, their messages and handles with them.

**Scheduler** (`sched.rs`). `Wait` stays `Copy`; the arms waited on live on the task:

```rust
enum Wait { …, Select }                       // the list is TaskRec::select
struct SelWait { chan: u32, send: bool, scope: u32 }
TaskRec { …, select: Vec<SelWait> }           // set before blocking, cleared after
```

- `refresh`: a `Select` waiter is ready when any entry's scope is cancelled (`World::blocked`), or
  any entry's channel is `recv_ready` / `send_ready` for its kind. Registration on several channels
  and withdrawal (the §11 paragraph after rule 8) are this scan: the task is woken once, and its
  entries are cleared when it runs again.
- `next_timer`: a `Select` waiter offers the deadline of every entry's scope.
- The deadlock report: `… waits at file:l:c to select: receive on channel 2, send on channel 5`
  (arm order, repeats kept).

**`Group.lines(take reader)` and `Group.chunks(take reader; max)`** (`natives/task.rs`). Make a
channel of capacity 1 (TK-19), then start a task in the group whose body is a new internal
callable, `Callable::Pump { reader: u32, tx: Arc<End>, chunk: Option<usize> }`, and return the
`Receiver`. Start it with the same `start_task` as `spawn` (so it counts against TK-13, gets a
child scope of the group, is cancelled with the unjoined tasks at the body's end, and is killed
with the group). `call_value` runs it as a loop (TK-20):

- read one item with the reader's own code: `lines` as `read_line` (ST-7), `chunks` as one
  `read(max)`: a chunk is whatever one `read` gives, up to `max` bytes, so a source that fills
  short gives short chunks mid-stream (TK-21). A refill from a file is a switch point already (TK-3);
- `Ok(None)` (end of input): stop. `Err(Cancelled)`: stop, nothing sent (the item type has no
  `Cancelled`). `Err(e)`: send `Err(e)`, then stop. `Ok(item)`: send `Ok(item)` and read again;
- the send is `Interp::send`, so it blocks while full and is a switch point. `Err(Cancelled)` or
  `Err(Closed)` from it stops the task; the item it held is lost (§11);
- on stopping, the reader is closed (`Reader.close`'s walk) and the channel closed. The callable
  is dropped by `task_main`, so the `Sender` goes with it (IMP-20). A kill unwinds without the
  close, which is abandoning the reader (ST-1).

`lines` and `chunks` are not switch points, as `spawn` is not (TK-3); the pump counts against
TK-13's 1,024 tasks. A trap in the pump (a package `fill` that traps) ends it as a trap of a task
in the group: the group is cancelled and the trap reaches the opener (rule 5, TK-7).

**Dead timers.** `Clock.after` made in a loop (the §11 idle timeout) leaves one pending timer per
pass. A timer whose channel has no `Receiver` left can never be seen, so `fire_timers` drops it and
`next_timer` ignores it; otherwise the clock would jump to instants nobody waits for.

`Callable::Pump` is never visible to a program: only `lines` and `chunks` make one, and only
`start_task` holds it. `NOT_BUILT` loses `("Group", ["lines", "chunks"])`.

## Errors and recovery

No diagnostics. Nothing panics: every lookup is `Eval`'s `internal`. A select whose lowering
cannot take its arm apart fails the test as `internal`; a `Positive` `max` below 1 ends the test as
not built (TK-15, ST-19).

## Spec gaps (decisions TK-16 to TK-22; TK-2, TK-3, TK-4, TK-10, TK-13 amended; SEL-9)

- TK-16 the choice's draw: after the switch point's own decision, one `index(n)` draw from the
  scheduler's SplitMix64 stream when `n >= 2` arms are ready, arms in written order (off and
  not-ready arms skipped); none with one. Each wake re-checks from the top and draws again if two
  or more are ready. Timers due at one instant fire before the wake (TK-4), so two `after` arms
  due together are both ready and the draw picks: this is the case TK-4 left to #207.
- TK-17 "the scope is cancelled during the wait" (rule 8): the scope of any live arm's `io`
  argument. One arm made alone would give `Err(Cancelled)` then, and rule 1 says the call behaves as
  on its own. Off arms do not count. Cancellation is checked before readiness (TK-5).
- TK-18 a timer whose `Receiver` is gone is dropped: it fires nowhere and does not move the
  clock. Not observable; pinned by a unit test.
- TK-19 the channel of `lines` and `chunks` has capacity 1. §16 leaves the sizes open: a
  **ruling** issue asks for them (#213), with 1 as the interim. `after` stays at 1 (TK-11).
- TK-20 the pump: a read that gives `Cancelled` ends it without sending; an `Err` is sent, then
  the channel closes; the reader is closed when the pump stops on its own, abandoned on a kill.
  Not-UTF-8 text is `Err(Failed("not UTF-8 text"))` and the line is consumed (ST-7).
- TK-21 a chunk of `chunks` is what one `Reader.read(max)` gives: up to `max` bytes, short
  wherever the source fills short or the reader's buffer runs out, never empty.
- TK-22 a select with every arm off is still a switch point, then runs `else`, even in a
  cancelled scope.
- TK-2 now names the select's draw; TK-4's firing order is unobservable (two due timers wake a
  select that then draws); TK-10 covers arm names and the arms not chosen (only a handle in a
  message, E0611 #210, could show the latter); TK-13 counts the reading tasks; TK-3 names `lines`
  and `chunks` as not switch points.
- SEL-9 (spec defect, ruling #214): the §11 example's `{ return x }` bodies are E0010.
- TK-17 is an interim reading, not a ruling: INV-2 keeps arms in one world, and with one scope
  among the arms, as in every reachable case, all readings agree; it has no case of its own.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `test/0031-select` | accepts | rule 5 bindings (`recv`: `Some`, `None`; `send`: `Ok`, `Closed` twice); rules 3–4 entry order and a skipped guard; `else` (rule 7, TK-22) including a cancelled scope, and as a switch point; waiting; idle timeout and overall deadline; rule 6 seeded picks over eight rounds (both arms picked, TK-16); two due timers; rule 8 during the wait and on entry; TK-4's deadline-beats-`after`; jumps; rule 1 (two ready `send` arms: one made; an unchosen `recv` keeps its message); the paragraph after rule 8 (woken by B, A's message stays) |
| `test/0032-group-lines` | accepts | `lines` split and end; empty input; `chunks` short fills and the reader buffer (TK-21); an `Err` sent then close; capacity 1 (TK-19) by a source that traps on a third refill; `Closed` stops the reader (TK-20); a file reader; the §11 program (formatted, SEL-9); not a switch point (TK-3) |
| `test/1020-select-failures` | rejects | the deadlock report; a true guard runs a trapping channel expression; a trap in a body; a trap in the reader reaching the opener; `max: 0` (TK-15); a cancelled select is no arm; more than 1,024 readers (TK-13) |
| `test/1016-stream-maker-not-built` (renamed from `1016-select-not-built`) | rejects | only `a_stream_maker_as_a_value` (#201) is left |
| unit tests | — | `a_select_wakes_on_any_channel`, `a_dead_timer_does_not_move_the_clock` |


## Review

- spec-reviewer (design, 5fa4dee): fix-then-ship. 7 MAJOR fixed before code: TK-2 names the select's draw; `else` in a cancelled scope recorded (TK-22) and pinned; cases for rule 1, for withdrawal, for rule 6 over many rounds, for the `Closed` stop; the candidate holds its handle. MINORs fixed: TK-10 and TK-13 extended, TK-21 names the reader buffer (a sized-reader case), TK-4's row reworded, the deadlock text says receive or send, the gaps heading and TK-17. The §11 example's E0010 went to ruling #214 (SEL-9).
- spec-reviewer (review, 8d62670): fix-then-ship. 3 MAJOR fixed in the same PR: the rule-8 rejecting case now fails on the select's value; `else_is_no_default` pins that `else` is no default arm; `a_cancelled_read_sends_nothing` and `text_that_is_not_utf8` pin TK-20's other branches. MINORs fixed: the §11 program's comment; 1016 renamed `1016-stream-maker-not-built`.
- rust-reviewer (review, 8d62670): ship. MINORs fixed: one readiness check (`World::chan_ready`), `draw` fails loudly, the ready arms counted without a `Vec`, the reader closed when its task cannot start, `index` shared, unit test for a `send` arm and a cancelled scope. Left as is: a cancelled read has no observable effect beyond types (a cancelled pump's `send` is cancelled too); an escaped `Receiver` of a cancelled reader reads `None`, as the spec's release of the last `Sender` closes it.
