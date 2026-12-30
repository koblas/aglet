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
