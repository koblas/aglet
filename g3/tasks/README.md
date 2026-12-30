# The Gate 3 change tasks

Gate 3 asks whether a model can change a real-size AGL program as cheaply as the same program in Go.
Here are 30 changes to `tariff`, the program that `../reference/SPEC.md` specifies, six of each of the
five kinds that the gate plan names. Ten more, two of each kind, are held out and not in this
repository.

The writer of the tasks saw no edits to the AGL guide. A second reader, a session that did not write
them and had not edited the guide either, checked the tasks and their hidden tests on 30 December 2026.
Its findings are worked into the tasks.

| Kind | Tasks |
| --- | --- |
| Add a field through every layer | 01 purchase order, 02 coupon cap, 03 tax number, 04 usage tag, 05 meter step, 06 grace days |
| Change a public signature | 07 rounding option, 08 grouped amounts, 09 date style, 10 warnings, 11 tiers over a month, 12 every unreadable file |
| Add a case to a sum type | 13 capped model, 14 refund event, 15 counting meters, 16 setup line, 17 coupon report, 18 Markdown format |
| Fix a bug from a failing test | 19 wrong repeat, 20 coupon too large, 21 lost day, 22 rate shown wrong, 23 seats forgotten, 24 third condition |
| Restructure behind unchanged tests | 25 CSV and JSON, 26 standing, 27 smaller render, 28 a module per report, 29 rates, 30 stages of loading |

## A task

| File | What it is | The model sees it |
| --- | --- | --- |
| `prompt.md` | The task in prose. It names what a user sees, and for a restructuring the modules, but no signature | yes |
| `given/failing/` | Bugs only: an input that shows the bug, with the right expected files | yes, as `failing/` |
| `bug/<lang>.patch` | Bugs only: puts the bug into a version. `patch -p1` in a copy of it | only its result |
| `hidden/<input>/` | Inputs like those of `../reference/sample/` | no |
| `hidden/sample/` | The expected files of `../reference/sample/` that the change alters | no |
| `solution.py` | The change as edits to `model.py`, and the planted faults. For a restructuring, the rules for the modules | no |

`model.py` is a model of the spec in Python, by the spec's second reader. The tool applies a task's
edits to it to get every expected file, so no expected file is written by hand.

```bash
python3 g3/tasks/tasks.py build  [TASK ...]   # write the expected files
python3 g3/tasks/tasks.py verify [TASK ...]   # check them, and count the faults that are caught
python3 g3/tasks/tasks.py score 06 --lang go --tree DIR -- DIR/tariff
```

`score` runs a changed program on all of `sample/` as the task leaves it, on the task's own inputs, and
checks the module rules of a restructuring. It then runs the version's own unit tests in `DIR`, with
`agl test`, `go test ./...` or `cargo test`, so that tool must be on the `PATH`. It exits 0, and the run
passes, only when nothing differs and the unit tests pass. The owner ruled so on 30 December 2026.

## Running one

Give the model a fresh copy of one version, with the bug patched in for tasks 19 to 24, and beside it
`SPEC.md`, `sample/`, `check.py`, `prompt.md` and `failing/` if there is one. Give it nothing else: no
other version, no file marked "no" above, not this README, no history of the repository.

Say the same in every language, before the prompt:

> The program in this directory follows SPEC.md, and `check.py` runs it on `sample/`. Make the change
> below. Where it says something else than SPEC.md, it counts, and so files in `sample/` that it
> touches may no longer be right. Change and add unit tests as the change needs.

## What the checks show

- **Planted faults.** The plan wants hidden tests to catch at least 80% of planted faults. `verify`
  plants 5 to 21 for each task and all are caught, in the held-out set too. The faults are the task
  writer's own, so this shows that the tests reach each rule, not that nothing slips through. The
  second reader planted 1,153 mechanical faults more in the open feature tasks and some by hand. The
  gaps found that way are closed.
- **The unchanged program fails** each task, so none passes by doing nothing.
- **The bugs** are in all three versions. With one planted, a version builds, passes its unit tests and
  all 139 commands of `sample/`, and fails `failing/`. For that, a few unit tests that told the bug
  were changed by the patch, so the three versions tell equally little.
- **Scoring** was tried on tasks 06 and 25. The writer solved both in Go, the second reader 06 in AGL
  and 25 in Rust. All score 0 differences, and the unchanged Go program fails both.

## Limits

- No task but those two was solved in a real version. Restructurings 26 to 30 were only checked to be
  possible as a graph of modules.
- `score` sees whether the unit tests pass, not whether they are good. A model that deletes a failing
  test passes it, so read the changes to the tests too.
- The module rules for a restructuring are necessary, not sufficient. They read imports, so they do not
  see a module that has the right name and the wrong contents.
- The tasks, the model and the hidden tests of these 30 are public. A model trained after December 2026
  may know them.

## The held-out set

It is one archive, `gate-3/held-out/held-out.tgz` in the files of the aglet project, with this SHA-256:

```
f6cb1f3faffb18899c5934cbe7f065a968e90212cb83dc835e2b2515318d9875
```

Unpacked, it is a directory for `tasks.py --set DIR`, laid out like this one.

- Open it only for a gate run, or for the second reader's check.
- Never use it to tune the guide, a prompt or the harness. Never copy from it into this repository, an
  issue, a pull request or a chat.
- Once a task of it has been seen by anyone who edits the guide, it is an open task.
