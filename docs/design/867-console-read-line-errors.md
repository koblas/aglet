# 867: `Console.read_line` reports bad text and failed reads

**Implements:** DOC-SPEC 13 `Console.read_line` (rev 856), ruling #867. **Pitfalls:** none new. **Status:** built

## Scope
`Console.read_line` becomes `Result<Option<String>, stream.Error | Cancelled>` in the checker,
`agl run` (simulated and real `Io`) and `agl build` (simulated and real). Under the real `Io` a
line that is not UTF-8 is `Err(Failed("not UTF-8 text"))` and is consumed (as ST-7); a failed
host read is an `Err`, not end of input. Replaces the interim reading of AR-20 (design 844).
Every caller in the repo that uses `?` widens its error set: `crates/agl/src/guide.md` (333,
1585-1586 prose signature, 1678), `docs/language/tests.md:201`, `docs/language/closures.md:194`,
`g1/tasks/17-line-numbers`, `conformance/test/0019-sim-console-env-log` (`shout`),
`run/0013-sim-console-read-line`, and the `agl-run` stdin cases (0293-0298, 1249-1252). The
simulated console changes only in type: its scripted lines are text, so its `Err(Failed)` branch
cannot be reached under `agl test` (ruling issue #872; default: no failure can be scripted).

## Design
- `crates/agl-check/std/io.agli`: the signature, as `Reader.read_line`'s with `stream.Error`.
- `agl-interp` `host/stdin.rs`: `Step` gains `Bad` (a line or a last part that is not UTF-8,
  consumed) and `Failed` (a host read error). Decoding is strict: `String::from_utf8`, no
  `from_utf8_lossy`. A read error no longer sets the sticky `eof`; it drops the bytes gathered
  for the current line (as ST-20) and reports `Failed`. The helper job hands back the error
  instead of `end = true`; `Interrupted` and `WouldBlock` stay non-errors.
- `agl-interp` `natives/sys.rs` `host_read_line`: `Bad` → `Err(Failed("not UTF-8 text"))`,
  `Failed` → `Err(Failed("standard input could not be read"))`, built as `Reader.read_line`'s
  stream errors are.
- `agl-rt` `stdin.rs`: the same two steps; `agl_rt_console_read_line` returns 4 for not
  UTF-8 and 5 for a failed read (0 line, 1 cancelled, 3 end stay). `lossy` goes.
- `agl-llvm` `emit/fs.rs` `read_line`: the result type's error is the union
  `stream.Error | Cancelled`; codes 4 and 5 build `Failed(<reason>)` into it, with a trace
  started at the call as for `Cancelled`. The simulated path is `Ok(None)` in the new type.
- Closed standard input (fd 0 closed): the end of input in both builds, as today. `agl run`
  already gives `Stdin::ended()` when the dup fails; agl-rt's `Stdin::open(0)` must check fd 0
  (`fcntl(F_GETFD)` fails with `EBADF`) and give the ended state, and the poller must not be
  able to take fd 0 first, or stdin would read the poller's descriptor.
- `crates/agl/tests/{run,build}_suite.rs`: a case with a `stdin-dir` file gets its own
  directory as standard input (a read fails with `EISDIR`), so a failed read is pinned end to
  end in both builds. AR-21 is extended by a new row.

## Errors and recovery
No new diagnostic. A caller whose error set lacks `stream.Error` gets the checker's existing
`?` error-set mismatch, `call-propagate-error-mismatch`; that is the expected break of this
change.

## Spec gaps
- **The reason of a failed host read.** The spec says only `Err` (`Failed`). Chosen:
  `Failed("standard input could not be read")`, fixed text, the same in both builds and on every
  host, so expected output matches everywhere; unlike AR-26, which prints the OS text in a
  failure report, this is a value a program may match on. Decision AR-49.
- **After a failed read.** Chosen: the error leaves no state; the bytes gathered for the line
  are dropped (ST-20) and the next call reads again. The end of input stays put (sticky), as
  today. A pending helper job adopted after a cancelled read (AR-19) that comes back with an
  error gives `Err` the same way. A descriptor that keeps failing gives `Err` each time. Only
  Helper mode is pinned end to end (a directory cannot be polled); the Fd path by unit test.
  Decision AR-49.
- **Closed standard input**: the end of input in both builds (above). Decision AR-49.
- **A last part with no newline that is not UTF-8** is `Err(Failed("not UTF-8 text"))`, consumed;
  the next call gives `None`. As ST-7. Decision AR-49.

## Conformance plan
| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `agl-run/0327-stdin-not-utf8-is-err` | accepts | a bad line is `Err(Failed("not UTF-8 text"))`, the next line reads, a bad last part too, then `None`; replaces `0299-stdin-not-utf8` |
| `agl-run/0328-stdin-read-fails-is-err` | accepts | `stdin-dir`: `Err(Failed(...))` twice, never `None` |
| `agl-run/1279-stdin-not-utf8-question` | rejects | `main`'s `?` gives the error: exit 1 and its report |
| `agl-run/1280-stdin-read-fails-question` | rejects | the same for a failed read |
| `check/0345-console-read-line-stream-error` | accepts | `?` in a function whose error set is `stream.Error \| Cancelled` |
| `check/1646-console-read-line-cancelled-only` | rejects | `call-propagate-error-mismatch` for `?` in a function whose error set is `Cancelled` alone |
| `test/0085-console-read-line-stream-error` | accepts | `agl test`: scripted lines through `?` into `stream.Error \| Cancelled`, then `None` |
| unit tests, agl-interp and agl-rt `stdin.rs` | — | a bad line then a good one; a read error mid-line drops the partial bytes and the next read works; an adopted job's error; closed fd 0 is the end; Fd-mode read error. Rename `a_directory_as_stdin_is_a_failed_read_and_a_lasting_end` |

## Seen, not filed
- agl-rt `stdin.rs` `fill` and `read_job`: `raw_alloc` returning null is taken as end of input.
- `docs/status.md:20` says `read_line` is not built under `agl run`; it is.
- The console's end of input is sticky, unlike a `Reader`'s (ST-24); not recorded in AR-18.

## Review
- spec-reviewer (design): fix-then-ship — 4 MAJOR, 3 MINOR folded into this note; simulated-failure gap filed as #872
- spec-reviewer (review, 0c3c87b8): fix-then-ship — 1 MAJOR (closed fd 0 unpinned) fixed in 0c02774f; 1 MINOR (AR-20 names deleted case) not fixed: the row is add-only, AR-49 records the replacement
- rust-reviewer (review, 0c3c87b8): fix-then-ship — same MAJOR fixed in 0c02774f; 1 MINOR (Fd-mode retry untested) fixed in 0c02774f
