# Five harder change tasks

Each asks for several linked changes at once: new fields, new rules for money and dates, and the output
that follows from them. They were written on 30 December 2026 to see whether Go falls below 95% on
harder work, after Claude Opus 5.6 passed all 30 tasks in `../tasks/` in Go. They are not part of the
gate and have had no second reader.

The layout, the scoring and what a model may see are those of `../tasks/README.md`:

```bash
python3 g3/tasks/tasks.py --set g3/harder verify
python3 g3/harness/loop.py run --set g3/harder --model claude-opus-5-6 --lang go 4
```

## The run of 30 December 2026

Claude Opus 5.6 at high effort, in Go, one run a task: 4 of 5 passed, for 7.27 USD at API prices, with a
mean of 183 s, 105 tool calls and 418,000 tokens. The miss was 41, on one line of one hidden check. Its
input defined an account twice, once with a payer and once without, and neither the prompt nor SPEC.md
says which line counts. The model took the first and said so; the hidden test took either. That input no
longer has the second payer. The result stands as it was measured, and the task was not run again.
