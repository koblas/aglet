# Changelog

## [0.2.0](https://github.com/koblas/aglet/compare/v0.1.0...v0.2.0) (2026-12-05)


### ⚠ BREAKING CHANGES

* **check:** `as` is now a reserved word, so a name spelled `as` no longer parses; rename it. A use such as `app.quotes.price()` is now E0155 instead of E0199; write the import's qualifier, `quotes.price()`. A dependency handle named `std` or after the package is now E0157 instead of being ignored; rename the handle.
* **check:** `test` blocks, `integration test` blocks, `expect` statements and `forall` blocks no longer parse (E0043 or E0050). Move each test into a function `fn name(t: Test)` in a `<name>_test.agl` file beside the module's files, and write `expect a == b` as `t.equal(a, want: b)`. `.expect(...)` on prelude types is now E0028. Code E0055 no longer exists.
* **check:** a function or closure body that contains a statement and ends in a bare value no longer returns that value; `agl check` reports E0330. Apply the safe fix (`agl fix`) to add `return`, and run `agl fmt` to turn a lone `{ return x }` body into `{ x }`.
* **lexer:** remove duration literals; write time.ms(800) instead
* rename Text to String and std.text to std.string

### Features

* bootstrap Rust compiler with devenv and lexer ([5418df4](https://github.com/koblas/aglet/commit/5418df48e6bbb778e0ac89fa5d49174b70035c0b))
* **check:** add capture, second-class storage and overlapping mut checks ([fe487b0](https://github.com/koblas/aglet/commit/fe487b09cfa4fc1ff064befcb6c04e244fedab3d))
* **check:** add E0232, E0502 and the ruled pattern checks ([#24](https://github.com/koblas/aglet/issues/24)) ([551fcbc](https://github.com/koblas/aglet/commit/551fcbc14022d26a5954ee932fef67d2c15bd8ac))
* **check:** add import aliases, one-token qualifiers and handle checks ([#64](https://github.com/koblas/aglet/issues/64)) ([369b0a6](https://github.com/koblas/aglet/commit/369b0a688b46bca6325a87af4531641092dce619))
* **check:** add match exhaustiveness and guard flow checks ([#69](https://github.com/koblas/aglet/issues/69)) ([b61456f](https://github.com/koblas/aglet/commit/b61456fd187f331c0a2cab43a9d90aa2e4a71e8c))
* **check:** add resource linearity checks ([fe487b0](https://github.com/koblas/aglet/commit/fe487b09cfa4fc1ff064befcb6c04e244fedab3d))
* **check:** apply the spec rulings through rev 238 ([#11](https://github.com/koblas/aglet/issues/11)) ([39694e8](https://github.com/koblas/aglet/commit/39694e8fd6b5acdcde23cba6295e0ad5a98719ca))
* **check:** check bounds, impl conformance and union methods ([#25](https://github.com/koblas/aglet/issues/25)) ([4914839](https://github.com/koblas/aglet/commit/4914839a1706c93042895929ff6d2c75851ba9eb))
* **check:** check refutable patterns and constructor sub-patterns ([#15](https://github.com/koblas/aglet/issues/15)) ([83bd633](https://github.com/koblas/aglet/commit/83bd633ebc08d35bb8a677cc27c6913f33011ac5))
* **check:** check type arguments of generic bounds ([#26](https://github.com/koblas/aglet/issues/26)) ([0d30334](https://github.com/koblas/aglet/commit/0d30334607f6aa70412ac2fb805056bbcfb8a8cd))
* **check:** label std math pairs and reject uses beside a nested change ([#115](https://github.com/koblas/aglet/issues/115)) ([7081bcc](https://github.com/koblas/aglet/commit/7081bcc8c7a6a7d975c019686b4316c5e07cf06c))
* **check:** load spec files as their own module ([#61](https://github.com/koblas/aglet/issues/61)) ([f460c55](https://github.com/koblas/aglet/commit/f460c559a549dd63abecfdba18ec930996f3d3dd))
* **check:** look up members and report unknown or private ones ([#16](https://github.com/koblas/aglet/issues/16)) ([5cd29ff](https://github.com/koblas/aglet/commit/5cd29ff9f5b7ceb3c14373baf97ca96c75e46d6f))
* **check:** reject base-interface impls on refinements and stray break ([#136](https://github.com/koblas/aglet/issues/136)) ([dcf7d45](https://github.com/koblas/aglet/commit/dcf7d4575ba9c2af5490736d96a290d7d48a3d39))
* **check:** reject mut self calls on receivers that cannot change ([#17](https://github.com/koblas/aglet/issues/17)) ([55de578](https://github.com/koblas/aglet/commit/55de578ae1abae85cb41cfff4450fd23a76a78a5))
* **check:** reject operands, elements and give-aways beside a change ([#119](https://github.com/koblas/aglet/issues/119)) ([491fbe5](https://github.com/koblas/aglet/commit/491fbe57f7e8955a6e3d26775bfdfe86523033b4))
* **check:** reject union calls whose signature differs by member ([#27](https://github.com/koblas/aglet/issues/27)) ([7992b27](https://github.com/koblas/aglet/commit/7992b27f29bb6a223acfe930fd5bffc178522ccd))
* **check:** replace test blocks with test functions in test files ([#31](https://github.com/koblas/aglet/issues/31)) ([3338cda](https://github.com/koblas/aglet/commit/3338cda31ec7dd7f0749a89508f16f0bea1e4689))
* **check:** report deprecated method calls ([#18](https://github.com/koblas/aglet/issues/18)) ([ae94305](https://github.com/koblas/aglet/commit/ae94305f57245ae268e353b3e17604783b87d6dc))
* **check:** report types used as values ([#19](https://github.com/koblas/aglet/issues/19)) ([f5de3cf](https://github.com/koblas/aglet/commit/f5de3cf93b5159703f82d29227a8a3157419a72c))
* **check:** require plain literals for SQL statements ([#20](https://github.com/koblas/aglet/issues/20)) ([366c417](https://github.com/koblas/aglet/commit/366c417f476b9f47cc91a8d52dac64fe41ab44de))
* **check:** require return in function bodies with statements ([#29](https://github.com/koblas/aglet/issues/29)) ([f1170a2](https://github.com/koblas/aglet/commit/f1170a2cde5fd01ca6dcec5a493891afc087586f))
* **check:** resolve items, visibility and deprecated functions ([#10](https://github.com/koblas/aglet/issues/10)) ([0efcc0d](https://github.com/koblas/aglet/commit/0efcc0d58d9806e8541d4be853e10d861b21698c))
* **check:** resolve modules, imports and local names ([#8](https://github.com/koblas/aglet/issues/8)) ([6aab7c7](https://github.com/koblas/aglet/commit/6aab7c7f862e3943afa787662c3712764f5e795b))
* **check:** type expressions, literals, calls and statements ([#12](https://github.com/koblas/aglet/issues/12)) ([27c7862](https://github.com/koblas/aglet/commit/27c78622e3f88e88d876671aa718c15d3ededcd1))
* **check:** type interface-path calls ([#23](https://github.com/koblas/aglet/issues/23)) ([b8ae999](https://github.com/koblas/aglet/commit/b8ae999568c81d9bbcd4de3a62ec606c31d7b52d))
* **check:** type std math, bytes and list; add E0260 and nested E0410 ([#112](https://github.com/koblas/aglet/issues/112)) ([cc823bd](https://github.com/koblas/aglet/commit/cc823bdf394b476758ed943d7802e3cefdb7dc15)), closes [#97](https://github.com/koblas/aglet/issues/97) [#105](https://github.com/koblas/aglet/issues/105) [#108](https://github.com/koblas/aglet/issues/108)
* **check:** type the I/O std and capability signatures ([#155](https://github.com/koblas/aglet/issues/155)) ([2906328](https://github.com/koblas/aglet/commit/29063288cfd09c0fc98fd2993b810b181dbfd675)), closes [#50](https://github.com/koblas/aglet/issues/50) [#74](https://github.com/koblas/aglet/issues/74) [#151](https://github.com/koblas/aglet/issues/151) [#146](https://github.com/koblas/aglet/issues/146) [#150](https://github.com/koblas/aglet/issues/150) [#152](https://github.com/koblas/aglet/issues/152) [#154](https://github.com/koblas/aglet/issues/154) [#153](https://github.com/koblas/aglet/issues/153)
* **check:** type the pure std and prelude methods ([#101](https://github.com/koblas/aglet/issues/101)) ([07bcfdf](https://github.com/koblas/aglet/commit/07bcfdf70665d5ec6b3ee206a876c7302025b6d8))
* **cli:** add agl api and api.agli interface files ([#90](https://github.com/koblas/aglet/issues/90)) ([435ed5e](https://github.com/koblas/aglet/commit/435ed5e982287f00b0fc322273b31fb630e8fa84))
* **cli:** run test functions with agl test ([#109](https://github.com/koblas/aglet/issues/109)) ([6efefd0](https://github.com/koblas/aglet/commit/6efefd053cb5fe0310165ff07a75812c8c55fd7b))
* **fmt:** break an `if` used as a statement (F-22) ([1b09cd3](https://github.com/koblas/aglet/commit/1b09cd3cc268439f346967ecca75a65fdb529661))
* **fmt:** canonical clause order; drop -&gt; () from declarations ([6a395e1](https://github.com/koblas/aglet/commit/6a395e1e7d4376c96c6166da0b12ac58c4194563))
* **fmt:** drop a trailing valueless return in unit bodies ([#30](https://github.com/koblas/aglet/issues/30)) ([7924ccc](https://github.com/koblas/aglet/commit/7924ccc1ed880f69724ed7cbc240e77e839fa536))
* **fmt:** keep single blank lines, collapse runs (F-1) ([2e8ba90](https://github.com/koblas/aglet/commit/2e8ba90ae376158fb08c09799fc64c9d5a6bb120))
* **fmt:** phase A — doc IR, printer, self-check, E0010, agl fmt ([0f583c7](https://github.com/koblas/aglet/commit/0f583c75a6f7ebf152582148350777d2d653d111))
* **fmt:** phase B — chains, parens, full layout ([f4b4465](https://github.com/koblas/aglet/commit/f4b44657e2d0f1a117a6d1a177356641a6c115a9))
* **fmt:** phase C — spec examples, sweep, stress tests, decisions ([a169e00](https://github.com/koblas/aglet/commit/a169e0093e73bb3e8b776af608f1c02bc6fe8a54))
* **fmt:** readability rulings for sums, arms, lists and `if …?` ([559734d](https://github.com/koblas/aglet/commit/559734d1d50f97b7288e7229fdce0ddd3a31ac38))
* **interp:** dispatch interface calls per instantiation ([#144](https://github.com/koblas/aglet/issues/144)) ([f47107d](https://github.com/koblas/aglet/commit/f47107df51e560ee9bc275bd899d409358c83d13))
* **interp:** run closures and lazy sequences ([#134](https://github.com/koblas/aglet/issues/134)) ([43080d7](https://github.com/koblas/aglet/commit/43080d7f9c0f64d128ac14561d9fcc70de07b68d))
* **interp:** run std methods and text formats in agl test ([#125](https://github.com/koblas/aglet/issues/125)) ([d69cc5e](https://github.com/koblas/aglet/commit/d69cc5ea66d7e2c2a0ac7ffadfba98cd349e698d))
* **interp:** run time, fs, console, env, log and rand on simulated io ([#164](https://github.com/koblas/aglet/issues/164)) ([be0a18a](https://github.com/koblas/aglet/commit/be0a18ad15e2ee5a6fff245117151bbc35ae4f1d)), closes [#161](https://github.com/koblas/aglet/issues/161)
* **interp:** trap on overflow and limits, and report traps in agl test ([#141](https://github.com/koblas/aglet/issues/141)) ([fd0273a](https://github.com/koblas/aglet/commit/fd0273a1fba9c165e849750e9a08d27e6e8ef82b))
* **lexer:** block closes on its last content line, strips shared indent ([6a395e1](https://github.com/koblas/aglet/commit/6a395e1e7d4376c96c6166da0b12ac58c4194563))
* **lexer:** constant "…" literals, f"…" interpolation and """ blocks ([6a395e1](https://github.com/koblas/aglet/commit/6a395e1e7d4376c96c6166da0b12ac58c4194563))
* **lexer:** remove duration literals; write time.ms(800) instead ([6a395e1](https://github.com/koblas/aglet/commit/6a395e1e7d4376c96c6166da0b12ac58c4194563))
* **parser:** agl parse, check runs the parser, spec-example corpus (phase C) ([cfdd098](https://github.com/koblas/aglet/commit/cfdd098cc681ddc1acbfa35bdc65d419e1c44df9))
* **parser:** guard let, deprecated use and the unit pattern ([6a395e1](https://github.com/koblas/aglet/commit/6a395e1e7d4376c96c6166da0b12ac58c4194563))
* **parser:** lossless CST parser for DOC-SPEC 2 (phase A) ([0acbf78](https://github.com/koblas/aglet/commit/0acbf7850740c2e8d5f2b47794624d3ffa8afa42))
* **parser:** recovery, syntax diagnostics and foreign idioms (phase B) ([6397f91](https://github.com/koblas/aglet/commit/6397f910035e901330ff9d01d47ea0b2d0ab3199))


### Bug Fixes

* **devenv:** run agl and docs on the current checkout ([#5](https://github.com/koblas/aglet/issues/5)) ([0c2e07d](https://github.com/koblas/aglet/commit/0c2e07d79b5de52351c9f3de289730c27d14dd64))
* **fmt:** code-review fix pass (S1–S9, R1–R11) ([7bc2eb5](https://github.com/koblas/aglet/commit/7bc2eb5465c466b396bebb579a6030f3bb0c9238))
* **fmt:** keep parens that start a refinement union; prefix minus by node ([f85ff97](https://github.com/koblas/aglet/commit/f85ff976bd6e67f9f45aef75032e555e419d03d4))
* **fmt:** measure a later group only up to its first break ([e524df2](https://github.com/koblas/aglet/commit/e524df226df8d9aa14086cedb20093d3ed28b28a))
* **fmt:** review fix pass for F-1 and F-22 ([4f289c9](https://github.com/koblas/aglet/commit/4f289c9741a32d016a4b6a95b4c93c34ac1e01d5))
* **fmt:** round-2 review fixes for the readability rulings ([33be53f](https://github.com/koblas/aglet/commit/33be53f5ef961747ed94bd0be17ef603de86edda))
* **lexer:** fix pass for the first lexer review ([995c2ea](https://github.com/koblas/aglet/commit/995c2ea99b87fdad3c9615d8ce98a1e4f2c03518))
* **lexer:** round-2 review findings ([a8d486f](https://github.com/koblas/aglet/commit/a8d486f04c6c96219ca2548d03b2258f575456b0))
* **parser:** code-review fix pass (S1–S12, R1–R10) ([9dd5f32](https://github.com/koblas/aglet/commit/9dd5f32d72a65fb5b59fb5cf716478beaafabf83))


### Refactoring

* rename Text to String and std.text to std.string ([6a395e1](https://github.com/koblas/aglet/commit/6a395e1e7d4376c96c6166da0b12ac58c4194563))


### Documentation

* add user documentation site ([#3](https://github.com/koblas/aglet/issues/3)) ([a99712d](https://github.com/koblas/aglet/commit/a99712d2cca8d3a81d167a57846eb8dfed5ff64e))
* bring status and toolchain pages to spec rev 208 ([6a395e1](https://github.com/koblas/aglet/commit/6a395e1e7d4376c96c6166da0b12ac58c4194563))
* **design:** 002 code-review findings ([938bffb](https://github.com/koblas/aglet/commit/938bffbdd05f03d94cd1b0e9bf181e528499cea7))
* **design:** 002 parser round-2 review fixes ([289dd19](https://github.com/koblas/aglet/commit/289dd19f7f32470ccd683398e52817fd5818866b))
* **design:** 003 formatter draft ([afa6876](https://github.com/koblas/aglet/commit/afa6876bc696fbb73d2651a4a3738b0fd2527989))
* **design:** 003 formatter reviewed (round 2 fixes) ([99371a2](https://github.com/koblas/aglet/commit/99371a234906f4e33ca4cae376f8154105298910))
* **design:** 003 formatter, round-1 review fixes ([e830ede](https://github.com/koblas/aglet/commit/e830edeb46cea083bd40c61cc5bb90656a329c0d))
* **design:** draft 002 parser ([cee3903](https://github.com/koblas/aglet/commit/cee39032845035b7143dcd7e361669a64ee4dbd1))
* **design:** revise 002 parser after design review ([2b55dc8](https://github.com/koblas/aglet/commit/2b55dc8c865603122fb4d58820f19b2a15dfe1ca))
* parser slice designed and reviewed ([4dcbd87](https://github.com/koblas/aglet/commit/4dcbd87d27316a860de0d4f74129ea03575781df))
* **parser:** decisions P-1..P-21, no-recursion rule ([9208023](https://github.com/koblas/aglet/commit/92080232475fec4e1e7181b62cc96dfc78b16f5f))
* **parser:** slice 002 built; deferred D1, D2 ([158bc08](https://github.com/koblas/aglet/commit/158bc08646e03e562392d5b91492ec141796aa59))
