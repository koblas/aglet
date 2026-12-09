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
| agl | 24/24 | 100% | 0.009 / 0.021 s (0 of 187) | 0.009 / 0.312 s (0 of 150) |
| go | 24/24 | 100% | 0.085 / 0.525 s (no line) | 0.266 / 3.075 s (no line) |

AGL / Go: **100%** (pass ≥ 80%, stop < 50%): **pass**.

Most frequent AGL diagnostics:

- `format-file-not-canonical`: 60
- `contract-refinement-not-proved`: 43
- `call-arguments-mismatch`: 17
- `call-positional-type-duplicate`: 12
- `name-member-unknown`: 9
- `name-shadowing-forbidden`: 9
- `syntax-loop-label-missing`: 4
- `call-type-argument-missing`: 3
- `call-value-unused`: 2
- `type-bound-not-satisfied`: 2
- `type-value-mismatch`: 2
- `import-name-unused`: 1
- `name-binding-unused`: 1
