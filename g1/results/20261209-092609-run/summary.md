# G1 run summary

| Task | agl | go |
| --- | --- | --- |
| 01-word-frequency | ✓ 3/3, 1.0 rounds | ✓ 3/3, 1.0 rounds |
| 02-run-length | ✓ 3/3, 1.0 rounds | ✓ 3/3, 1.0 rounds |
| 03-roman-numerals | ✓ 3/3, 1.0 rounds | ✓ 3/3, 1.0 rounds |
| 04-spiral-order | ✓ 3/3, 1.0 rounds | ✓ 3/3, 1.0 rounds |
| 05-balanced-brackets | ✓ 3/3, 1.0 rounds | ✓ 3/3, 1.0 rounds |
| 06-merge-intervals | ✓ 3/3, 1.0 rounds | ✓ 3/3, 1.0 rounds |
| 07-primes | ✓ 3/3, 1.0 rounds | ✓ 3/3, 1.0 rounds |
| 08-anagram-groups | ✓ 3/3, 1.0 rounds | ✓ 3/3, 1.0 rounds |
| 09-bank-account | ✓ 3/3, 1.0 rounds | ✓ 3/3, 1.0 rounds |
| 10-expression-eval | ✓ 3/3, 1.0 rounds | ✓ 3/3, 1.0 rounds |
| 11-inventory | ✓ 3/3, 1.0 rounds | ✓ 3/3, 1.0 rounds |
| 12-csv-records | ✓ 3/3, 1.0 rounds | ✓ 3/3, 1.0 rounds |
| 13-vending-machine | ✓ 3/3, 1.0 rounds | ✓ 3/3, 1.0 rounds |
| 14-rpn-calculator | ✓ 3/3, 1.0 rounds | ✓ 3/3, 1.0 rounds |
| 15-unit-quantities | ✓ 3/3, 1.0 rounds | ✓ 3/3, 1.0 rounds |
| 16-library-loans | ✓ 3/3, 1.0 rounds | ✓ 3/3, 1.0 rounds |
| 17-line-numbers | ✓ 3/3, 1.0 rounds | ✓ 3/3, 1.0 rounds |
| 18-config-file | ✓ 3/3, 1.0 rounds | ✓ 3/3, 1.0 rounds |
| 19-retry-backoff | ✓ 3/3, 1.0 rounds | ✓ 3/3, 1.0 rounds |
| 20-backup-dir | ✓ 3/3, 1.0 rounds | ✓ 3/3, 1.0 rounds |
| 21-parallel-map | ✓ 3/3, 1.0 rounds | ✓ 3/3, 1.0 rounds |
| 22-pipeline | ✓ 3/3, 1.0 rounds | ✓ 3/3, 1.0 rounds |
| 23-worker-pool | ✓ 3/3, 1.0 rounds | ✓ 3/3, 1.0 rounds |
| 24-rate-limiter | ✓ 3/3, 1.0 rounds | ✓ 3/3, 1.0 rounds |

| Language | Tasks passed | Rate | Re-check median / max (> 1 s) | Test median / max (> 10 s) |
| --- | --- | --- | --- | --- |
| agl | 24/24 | 100% | 0.010 / 0.033 s (0 of 208) | 0.009 / 0.214 s (0 of 146) |
| go | 24/24 | 100% | 0.087 / 0.552 s (no line) | 0.275 / 3.833 s (no line) |

AGL / Go: **100%** (pass ≥ 80%, stop < 50%): **pass**.

Most frequent AGL diagnostics:

- `format-file-not-canonical`: 76
- `call-arguments-mismatch`: 18
- `match-field-unknown`: 12
- `call-positional-type-duplicate`: 11
- `format-return-redundant`: 5
- `syntax-loop-label-missing`: 5
- `type-bound-not-satisfied`: 5
- `call-type-argument-missing`: 3
- `call-value-unused`: 3
- `contract-refinement-not-proved`: 3
- `type-value-mismatch`: 3
- `name-private-type-exposed`: 2
- `name-value-unknown`: 2
- `call-return-missing`: 1
- `import-name-unused`: 1
