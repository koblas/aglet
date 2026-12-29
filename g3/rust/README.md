# tariff in Rust

The Rust version of the Gate 3 reference program. [SPEC.md](../reference/SPEC.md) says what it does.
It is a package of its own, outside the compiler's workspace, and has no dependencies.

    cargo test
    cargo build --release
    python3 ../reference/check.py target/release/tariff

A few modules go beyond the spec's list: `digits` (numbers as plain digits, for `money`, `calendar`
and `fields`), `line` (invoice lines, split from `invoice`), `token` (split from `filter`) and
`input` (the loaded input as one value). `testing` and `scratch` are only built for tests.
