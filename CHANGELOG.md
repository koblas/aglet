# Changelog

## [0.2.0](https://github.com/koblas/aglet/compare/v0.1.0...v0.2.0) (2026-12-12)


### ⚠ BREAKING CHANGES

* **syntax:** the clause spellings `deprecated use f`, a `noalloc` clause and `bench "..." budget(...)` are rejected (syntax-attribute-spelling-stale). Run `agl fix` to rewrite them as `@deprecated("use f")`, `@noalloc` and `@budget(...)` above the declaration. A `deprecated use` function keeps its body, which is now the migration that callers are rewritten to.
* **fmt:** agl fmt no longer rewrites `while true`, a lone `return e` body or a redundant conversion, and agl check now rejects `!x.is_some()` and the other negated variant tests. Run `agl fix` to apply these rewrites.
* **check:** a program that binds the same name twice in one block, accepted since #627, is now rejected with name-shadowing-forbidden. Rename the second binding, or use one `var` and assign to it.
* **check:** a type parameter named like a prelude constructor (`fn pick<Some>`) and a repeated name in an interface or foreign signature's parameter list, both accepted before, are now `name-shadowing-forbidden`. Rename the parameter.
* **syntax:** a range written `a..b` no longer compiles. Write `a..<b` for the old meaning (end left out), or `a..=b` to include the end; `agl fix` rewrites every `a..b` as `a..<b`.
* **check:** a dependency that declares foreign items without a root grant is now `foreign-grant-missing`; two manifests asking for disagreeing revisions of one git package are now `package-revision-duplicate`; and `agl test` on a package whose dependency does not check now reports `package-dependency-invalid` and runs nothing. Grant the dependency's root handle in `[grants] foreign`, add a root `[dependencies]` entry that pins the revision, or fix the dependency.
* **check:** a `path` dependency with no agl.toml behind it, a package cycle, a `rev` that is not 7-40 lowercase hex digits, or an empty or absolute `path` is now an error, and a dependency that fails its own check fails the root's check. Fix: point `path` at a real package, write the full or abbreviated commit hash, and run `agl check` in the failing dependency.
* **check:** an interface path whose `Self` arguments put a literal or a `todo` before a refinement value is now judged at that value's level, so `Two.two(todo, lw)` with `Two` implemented on `LongWord` is the second spelling (E0199) with a safe fix to `LongWord.two`; run `agl fix`.
* **diag:** diagnostics print names such as `type-value-mismatch` instead of codes such as `E0200`, the JSON output has no `rule` field, and `agl explain` takes a name. Tools that match on codes must match on the names in docs/toolchain/diagnostics.md.
* **check:** a package that hands a function to dependency code anywhere now gets E0260 (or E0263) on a constant whose initializer makes a dependency call given a dependency value, when a handed function reads that constant (or reaches foreign code), even if that call was never given the function, as in `let a: Int = billing.client().apply(1)` with `billing.Mode.Fast(reads)` elsewhere and `reads` reading `a`. Fix: compute the constant without the dependency call, or stop the handed function from reading the constant. A dependency call given only a function taken into a function-typed package place no longer reaches it.
* **check:** programs that hand a function value to a dependency through a local, or whose constants hand one reaching a foreign call to a dependency, now get E0260 or E0263. Break the cycle or move the foreign call out of the constant's reach.
* **check:** a refinement's type path to a deeper level's item (`LongWord.tag(w)`, `Tiny.tag(s)`) is now E0199: write the level's own type path (`Word.tag(w)`) or the interface path (`Tag.tag(s)`). An interface path whose nested `Self` settles at the level whose impl runs (`Many.many([w])` with `impl Many for Word`) is now E0199 instead of
* **check:** a program that writes a type nesting a generic refinement more than 128 levels deep at a use, previously accepted silently, is now rejected with E0254. Shorten the chain to at most 128 levels.
* **check:** a refinement whose chain of bases runs through a type argument back to itself, or past 128 levels, was accepted and is now E0254; a growing refinement cycle (`type G<T> = W<G<List<T>>> in ..`, `type P<T> = P<List<T>> in ..`) reports E0254 instead of E0251. Give such a refinement a base whose chain ends.
* **check:** `w.len()` on a refinement whose chain has an inherent `len` (such as a `String` root) now runs that method, not an interface `len` implemented for the refinement; call the hidden one as `Lenny.len(w)`. `I.f(p)`, where `f` takes `Self` and `p` is a refinement that does not take `I` because its members hand back `Self` (such as `Dbl.dbl(p)` on a refined `Int`), is now E0240; call it on the base value. `I.f(w)` whose impl is on a package level of `w`'s chain is now E0199; write the type path its safe fix gives, such as `Word.f(w)`.
* **check:** a package that calls a method on a dependency value, or an associated function of a dependency type, with a function value that reads the calling constant is now rejected with E0260; and a static call of an impl function whose signature never mentions a bounded owner type parameter is now E0210. Mention the parameter in the signature, or move the function out of the generic impl.
* **check:** type generic refinements at their substituted base ([#515](https://github.com/koblas/aglet/issues/515))
* **check:** an `impl` of `Ord` or of an interface with laws for a type that is not `Data` (or a generic impl without `T: Data`) is now E0250. Implement it for a `Data` type or add the bound `T: Data`.
* **check:** `I.m(x)` on a refinement where `x.m()` reaches the same impl is now E0199; rewrite it as `x.m(...)` (the safe fix does this).
* **fmt:** agl fmt now writes a space between a refinement's len and a range with no low end (String len ..=64), and none between .. or ..= and a parenthesised high end ((0, 0)..=(1, 1)). A file formatted the old way gets E0010; run agl fmt.
* **check:** a call whose type argument nothing decides is now E0210 where it checked clean before, e.g. `Seq.empty().count()`, `[].len()`, `None == None`, `match Ok(1) { ... }`, `json.decode(s).is_ok()`, `let n = f()?` with `fn f<E>() -> Result<Int, E>`. Write the type argument (`Seq.empty<Int>()`) or give the value an annotated `let`.
* **check:** a law whose parameter type is never Data (a function, a capability such as Io, a Seq, a resource) is now error E0250, so a package that declares one no longer checks. Such a law could never pass agl test. Change the parameter to a Data type, or build the value inside the law body.
* **check:** agl fmt now writes ranges whose low end is true, false, self, Self or todo without a space before .. or ..= (false..=true). A file formatted the old way (false ..=true) gets E0010; run agl fmt.
* **check:** a malformed agl.toml now reports E0940 instead of E0999, and manifests that were accepted before are now rejected: unknown top-level tables or keys, unknown keys in [package], [grants], [protect] or [bootstrap], a dependency that is not { path } or { git, rev }, and a malformed [foreign] table. Fix the manifest as the message says, and match on E0940 where scripts matched E0999.
* **check:** a test function must now be named `test_…`. An existing `fn name(t: Test)` in a test file no longer runs, and is reported as E0803 with a fix that renames it to `fn test_name(t: Test)`.
* **check:** `requires` on a type that is not a resource, or naming a method that is not a `take self` method of the type, is E0504; a resource type holding a field whose type declares `requires` must declare `requires` itself (E0506); and joining or cancelling a task taken without `take` is E0503. Declare the type `resource` with its finishing methods, and take the task with `take`.
* **check:** fs.File, net.Conn and net.Listener lose their capability-taking methods (read, write, close, accept(net)); open a file with files.open(p) for a stream.Reader or files.create(p) for a stream.Writer, and split a connection with conn.split(). task.Sender and task.Receiver are now the prelude's Sender and Receiver: drop the `task.` qualifier. Task.join(take self) returns T, not Result<T, Cancelled>: drop the extra `?`.
* **interp:** Rand.int and Rand.float are gone. Build a generator instead: rand.Secure.from(io.rand).int(low:, high:) for unpredictable values, or rand.Seeded.from(seed) for a repeatable stream.
* **check:** `as` is now a reserved word, so a name spelled `as` no longer parses; rename it. A use such as `app.quotes.price()` is now E0155 instead of E0199; write the import's qualifier, `quotes.price()`. A dependency handle named `std` or after the package is now E0157 instead of being ignored; rename the handle.
* **check:** `test` blocks, `integration test` blocks, `expect` statements and `forall` blocks no longer parse (E0043 or E0050). Move each test into a function `fn name(t: Test)` in a `<name>_test.agl` file beside the module's files, and write `expect a == b` as `t.equal(a, want: b)`. `.expect(...)` on prelude types is now E0028. Code E0055 no longer exists.
* **check:** a function or closure body that contains a statement and ends in a bare value no longer returns that value; `agl check` reports E0330. Apply the safe fix (`agl fix`) to add `return`, and run `agl fmt` to turn a lone `{ return x }` body into `{ x }`.
* **lexer:** remove duration literals; write time.ms(800) instead
* rename Text to String and std.text to std.string

### Features

* bootstrap Rust compiler with devenv and lexer ([5418df4](https://github.com/koblas/aglet/commit/5418df48e6bbb778e0ac89fa5d49174b70035c0b))
* **check:** accept lossless conversions written as T(value) ([#237](https://github.com/koblas/aglet/issues/237)) ([02088c9](https://github.com/koblas/aglet/commit/02088c9234ed4790e2a5ef1b849842167bc036ee))
* **check:** add capture, second-class storage and overlapping mut checks ([fe487b0](https://github.com/koblas/aglet/commit/fe487b09cfa4fc1ff064befcb6c04e244fedab3d))
* **check:** add E0232, E0502 and the ruled pattern checks ([#24](https://github.com/koblas/aglet/issues/24)) ([551fcbc](https://github.com/koblas/aglet/commit/551fcbc14022d26a5954ee932fef67d2c15bd8ac))
* **check:** add import aliases, one-token qualifiers and handle checks ([#64](https://github.com/koblas/aglet/issues/64)) ([369b0a6](https://github.com/koblas/aglet/commit/369b0a688b46bca6325a87af4531641092dce619))
* **check:** add is_empty to Map and Set, report item clash as import ([#630](https://github.com/koblas/aglet/issues/630)) ([cedb3f3](https://github.com/koblas/aglet/commit/cedb3f3dcce92965e1a0590d72d15e23d8b2956d)), closes [#617](https://github.com/koblas/aglet/issues/617) [#618](https://github.com/koblas/aglet/issues/618)
* **check:** add is_none and is_err and suggest the nearest member ([#626](https://github.com/koblas/aglet/issues/626)) ([bb61428](https://github.com/koblas/aglet/commit/bb6142882ba87ca0829e3ac28a660baa7781d83f)), closes [#613](https://github.com/koblas/aglet/issues/613)
* **check:** add match exhaustiveness and guard flow checks ([#69](https://github.com/koblas/aglet/issues/69)) ([b61456f](https://github.com/koblas/aglet/commit/b61456fd187f331c0a2cab43a9d90aa2e4a71e8c))
* **check:** add resource linearity checks ([fe487b0](https://github.com/koblas/aglet/commit/fe487b09cfa4fc1ff064befcb6c04e244fedab3d))
* **check:** allow a binding to shadow a visible name ([#627](https://github.com/koblas/aglet/issues/627)) ([4ca88d1](https://github.com/koblas/aglet/commit/4ca88d1b71b0cfae187630513b2b04e18c560e59))
* **check:** apply the spec rulings through rev 238 ([#11](https://github.com/koblas/aglet/issues/11)) ([39694e8](https://github.com/koblas/aglet/commit/39694e8fd6b5acdcde23cba6295e0ad5a98719ca))
* **check:** catch cycles via locals and foreign calls via dependencies ([#545](https://github.com/koblas/aglet/issues/545)) ([8546aeb](https://github.com/koblas/aglet/commit/8546aeb668214a1c46cee010a9a8e904e8c8bef1))
* **check:** catch cycles via untyped calls, flag bounded owner params ([#530](https://github.com/koblas/aglet/issues/530)) ([b90703c](https://github.com/koblas/aglet/commit/b90703cc39a5a78a264d35a7dfd0983fcbffabce)), closes [#502](https://github.com/koblas/aglet/issues/502) [#516](https://github.com/koblas/aglet/issues/516)
* **check:** check bounds, impl conformance and union methods ([#25](https://github.com/koblas/aglet/issues/25)) ([4914839](https://github.com/koblas/aglet/commit/4914839a1706c93042895929ff6d2c75851ba9eb))
* **check:** check call type arguments and cycles through bound calls ([#334](https://github.com/koblas/aglet/issues/334)) ([9f7ffe0](https://github.com/koblas/aglet/commit/9f7ffe045e2d0021def9faaba9bc5449b9b3972f))
* **check:** check dependency revs and grants; agl test runs their code ([#594](https://github.com/koblas/aglet/issues/594)) ([7872777](https://github.com/koblas/aglet/commit/7872777945d97b108625872206039cea7c343a2f))
* **check:** check main's signature and type result in ensures lambdas ([#425](https://github.com/koblas/aglet/issues/425)) ([6d17322](https://github.com/koblas/aglet/commit/6d173228f19a85a029a79a81e6e09f290444edd3))
* **check:** check matching patterns, prove literals and build R.of ([#392](https://github.com/koblas/aglet/issues/392)) ([8e27cb8](https://github.com/koblas/aglet/commit/8e27cb84f4bf1360eac3c57c64055554df79cd28))
* **check:** check refinement bounds and prove refinement chains ([#320](https://github.com/koblas/aglet/issues/320)) ([6df1b30](https://github.com/koblas/aglet/commit/6df1b307fbaf4b3d5ed86eee9f086d9cbc273531))
* **check:** check refutable patterns and constructor sub-patterns ([#15](https://github.com/koblas/aglet/issues/15)) ([83bd633](https://github.com/koblas/aglet/commit/83bd633ebc08d35bb8a677cc27c6913f33011ac5))
* **check:** check select arms, guards and else ([#196](https://github.com/koblas/aglet/issues/196)) ([2606c83](https://github.com/koblas/aglet/commit/2606c83e017c5ee1ed4b9b92845da3de6cbe05fd))
* **check:** check self-release, requires and defer on resources ([#199](https://github.com/koblas/aglet/issues/199)) ([548d90d](https://github.com/koblas/aglet/commit/548d90d4e1674205699bd3b5d5d187816059dfd2))
* **check:** check type arguments of generic bounds ([#26](https://github.com/koblas/aglet/issues/26)) ([0d30334](https://github.com/koblas/aglet/commit/0d30334607f6aa70412ac2fb805056bbcfb8a8cd))
* **check:** close prelude types and check std type-argument bounds ([#269](https://github.com/koblas/aglet/issues/269)) ([6a1005d](https://github.com/koblas/aglet/commit/6a1005da5ffc03077098b2f22f74caa145c5919e))
* **check:** drop proved requires from traps, route taken reach via hub ([#488](https://github.com/koblas/aglet/issues/488)) ([7cd6867](https://github.com/koblas/aglet/commit/7cd68678fd41ce2c3fc1b4f104ab265863e62790))
* **check:** elide proved overflow checks and add agl query overflow ([#495](https://github.com/koblas/aglet/issues/495)) ([d9481ab](https://github.com/koblas/aglet/commit/d9481abe24d3fd701830861c7c911b7d93578b35))
* **check:** find cycles through std ord and check interface path lists ([#371](https://github.com/koblas/aglet/issues/371)) ([e549f32](https://github.com/koblas/aglet/commit/e549f32ce0fc0ccae4b915e3d663bc1dc2554209))
* **check:** fold bound methods and type every refinement bound ([#449](https://github.com/koblas/aglet/issues/449)) ([5d0d7a9](https://github.com/koblas/aglet/commit/5d0d7a9398754ff1de10580bc87c1e3783a57cad))
* **check:** fold computed refinement bounds and reach generic decodes ([#431](https://github.com/koblas/aglet/issues/431)) ([0f55b5b](https://github.com/koblas/aglet/commit/0f55b5b7d611df5df030762c5e03aac7b12bda59))
* **check:** forbid rebinding a name in the same block ([#631](https://github.com/koblas/aglet/issues/631)) ([a302f20](https://github.com/koblas/aglet/commit/a302f201d2f738211ac26183789d383ba2b384de))
* **check:** join bare and nested generic-call arguments in any order ([#519](https://github.com/koblas/aglet/issues/519)) ([1f397b0](https://github.com/koblas/aglet/commit/1f397b0238f6b074354e151e0243234b02063375))
* **check:** join refinements inside type arguments in either order ([#473](https://github.com/koblas/aglet/issues/473)) ([cb34bee](https://github.com/koblas/aglet/commit/cb34bee3d26426b76740c5592b5dd87935301bee))
* **check:** judge dependency reach by type, not by following values ([#563](https://github.com/koblas/aglet/issues/563)) ([6bd3012](https://github.com/koblas/aglet/commit/6bd30123c73a410159b583b58ecb30965c2b5c6d)), closes [#541](https://github.com/koblas/aglet/issues/541)
* **check:** keep Self-yielding bounds off refinements, join args ([#301](https://github.com/koblas/aglet/issues/301)) ([d369d6e](https://github.com/koblas/aglet/commit/d369d6e1b5b89acd35b7d9f3fa19b20a967d652b))
* **check:** label std math pairs and reject uses beside a nested change ([#115](https://github.com/koblas/aglet/issues/115)) ([7081bcc](https://github.com/koblas/aglet/commit/7081bcc8c7a6a7d975c019686b4316c5e07cf06c))
* **check:** let a refinement's base methods hide its interface methods ([#531](https://github.com/koblas/aglet/issues/531)) ([8677fbe](https://github.com/koblas/aglet/commit/8677fbe57090fc8e387f91b73e288df6ceaaa00b))
* **check:** limit refinement type paths to their own level ([#549](https://github.com/koblas/aglet/issues/549)) ([00d07e6](https://github.com/koblas/aglet/commit/00d07e6f4bcde4f075d911e2ac9a2d5d418b4d4e))
* **check:** load path dependencies and check them in the root's build ([#580](https://github.com/koblas/aglet/issues/580)) ([1580246](https://github.com/koblas/aglet/commit/15802467e16a162bd3bf5c47bdb0854b04a677f7))
* **check:** load spec files as their own module ([#61](https://github.com/koblas/aglet/issues/61)) ([f460c55](https://github.com/koblas/aglet/commit/f460c559a549dd63abecfdba18ec930996f3d3dd))
* **check:** look up members and report unknown or private ones ([#16](https://github.com/koblas/aglet/issues/16)) ([5cd29ff](https://github.com/koblas/aglet/commit/5cd29ff9f5b7ceb3c14373baf97ca96c75e46d6f))
* **check:** narrow a var by a guard until it changes ([#628](https://github.com/koblas/aglet/issues/628)) ([69b8959](https://github.com/koblas/aglet/commit/69b895922813485809f80da2cf960b748816b724)), closes [#612](https://github.com/koblas/aglet/issues/612)
* **check:** narrow api reach to the impls a site can run ([#332](https://github.com/koblas/aglet/issues/332)) ([00ff844](https://github.com/koblas/aglet/commit/00ff84402c5bc1132a9ab1f300e493b8d9550235))
* **check:** offer label fixes for tuple-style constructors ([#674](https://github.com/koblas/aglet/issues/674)) ([08359ef](https://github.com/koblas/aglet/commit/08359efb7116de1260b9da3ddcc5a9da2f1aaca1))
* **check:** prove refinements and divisors with interval arithmetic ([#287](https://github.com/koblas/aglet/issues/287)) ([0efb34e](https://github.com/koblas/aglet/commit/0efb34edc67a6c077b44bdd002edcf327176ca27)), closes [#241](https://github.com/koblas/aglet/issues/241) [#103](https://github.com/koblas/aglet/issues/103)
* **check:** reach the root of a 128-level chain, flag refinement paths ([#512](https://github.com/koblas/aglet/issues/512)) ([fe6293d](https://github.com/koblas/aglet/commit/fe6293db02fd30afeae1d747f7184ec8144ccd84))
* **check:** read constant refinement bounds and blame unchecked levels ([#414](https://github.com/koblas/aglet/issues/414)) ([4244b0b](https://github.com/koblas/aglet/commit/4244b0bd6a7553d304871a2544108f6d3f174e76))
* **check:** read the [foreign] table and report bad agl.toml as E0940 ([#448](https://github.com/koblas/aglet/issues/448)) ([29f006c](https://github.com/koblas/aglet/commit/29f006c3607289ddd1a9bd47fe699b1b2ccfad46))
* **check:** reject base-interface impls on refinements and stray break ([#136](https://github.com/koblas/aglet/issues/136)) ([dcf7d45](https://github.com/koblas/aglet/commit/dcf7d4575ba9c2af5490736d96a290d7d48a3d39))
* **check:** reject handles in messages, impure guards and stray take ([#273](https://github.com/koblas/aglet/issues/273)) ([09b6e83](https://github.com/koblas/aglet/commit/09b6e830f3a54a4ebf417c48a24091f1a4bcf6a8))
* **check:** reject mut self calls on receivers that cannot change ([#17](https://github.com/koblas/aglet/issues/17)) ([55de578](https://github.com/koblas/aglet/commit/55de578ae1abae85cb41cfff4450fd23a76a78a5))
* **check:** reject operands, elements and give-aways beside a change ([#119](https://github.com/koblas/aglet/issues/119)) ([491fbe5](https://github.com/koblas/aglet/commit/491fbe57f7e8955a6e3d26775bfdfe86523033b4))
* **check:** reject operator impls on refinements, type old in ensures ([#367](https://github.com/koblas/aglet/issues/367)) ([6143c26](https://github.com/koblas/aglet/commit/6143c268851da7a34b7c45d2646a0da0fc236798))
* **check:** reject union calls whose signature differs by member ([#27](https://github.com/koblas/aglet/issues/27)) ([7992b27](https://github.com/koblas/aglet/commit/7992b27f29bb6a223acfe930fd5bffc178522ccd))
* **check:** replace test blocks with test functions in test files ([#31](https://github.com/koblas/aglet/issues/31)) ([3338cda](https://github.com/koblas/aglet/commit/3338cda31ec7dd7f0749a89508f16f0bea1e4689))
* **check:** report a bench outside spec/ ([#553](https://github.com/koblas/aglet/issues/553)) ([18a8985](https://github.com/koblas/aglet/commit/18a898504d15cc07b9bf4dede281d1e5b4e6db81))
* **check:** report a refinement chain past 128 levels as E0254 ([#497](https://github.com/koblas/aglet/issues/497)) ([a15d4d0](https://github.com/koblas/aglet/commit/a15d4d0a54adfe91a559008187598e04acbae7a4))
* **check:** report an inferred refinement chain past 128 levels ([#583](https://github.com/koblas/aglet/issues/583)) ([2805bb5](https://github.com/koblas/aglet/commit/2805bb5489feee8ecbe530736d34b59dc7ad8f61))
* **check:** report deprecated method calls ([#18](https://github.com/koblas/aglet/issues/18)) ([ae94305](https://github.com/koblas/aglet/commit/ae94305f57245ae268e353b3e17604783b87d6dc))
* **check:** report E0210 at every undecided type argument ([#492](https://github.com/koblas/aglet/issues/492)) ([11600e5](https://github.com/koblas/aglet/commit/11600e531e0417f75db7ce2ee623ec90f296d875))
* **check:** report E0250 at an impl that makes a law param not Data ([#513](https://github.com/koblas/aglet/issues/513)) ([fafffec](https://github.com/koblas/aglet/commit/fafffec7d56b13836f96d87aeb4d6c5441e01901))
* **check:** report E0254 for refinement chains through type arguments ([#534](https://github.com/koblas/aglet/issues/534)) ([94be32b](https://github.com/koblas/aglet/commit/94be32be60b0e2fdbdf9d39f6d4b709011528749))
* **check:** report E0254 for refinement chains too deep at a use ([#550](https://github.com/koblas/aglet/issues/550)) ([822ad3b](https://github.com/koblas/aglet/commit/822ad3b6a81a7da8e6571985bd9238b2cef95cc5))
* **check:** report refinement base cycles and fix interval cascades ([#366](https://github.com/koblas/aglet/issues/366)) ([b545a49](https://github.com/koblas/aglet/commit/b545a494be0ebe19e61a24c86771c776e25badc3))
* **check:** report types used as values ([#19](https://github.com/koblas/aglet/issues/19)) ([f5de3cf](https://github.com/koblas/aglet/commit/f5de3cf93b5159703f82d29227a8a3157419a72c))
* **check:** report ungranted foreign items and types C cannot take ([#362](https://github.com/koblas/aglet/issues/362)) ([17d419c](https://github.com/koblas/aglet/commit/17d419c7ffde6ba8050ebb4addf8b40845dbffb7))
* **check:** require Data law params, run laws at generic instances ([#484](https://github.com/koblas/aglet/issues/484)) ([fa9e8b2](https://github.com/koblas/aglet/commit/fa9e8b23da145c90c6bb97b1dc43aa023da2c011))
* **check:** require plain literals for SQL statements ([#20](https://github.com/koblas/aglet/issues/20)) ([366c417](https://github.com/koblas/aglet/commit/366c417f476b9f47cc91a8d52dac64fe41ab44de))
* **check:** require return in function bodies with statements ([#29](https://github.com/koblas/aglet/issues/29)) ([f1170a2](https://github.com/koblas/aglet/commit/f1170a2cde5fd01ca6dcec5a493891afc087586f))
* **check:** resolve items, visibility and deprecated functions ([#10](https://github.com/koblas/aglet/issues/10)) ([0efcc0d](https://github.com/koblas/aglet/commit/0efcc0d58d9806e8541d4be853e10d861b21698c))
* **check:** resolve modules, imports and local names ([#8](https://github.com/koblas/aglet/issues/8)) ([6aab7c7](https://github.com/koblas/aglet/commit/6aab7c7f862e3943afa787662c3712764f5e795b))
* **check:** retype the I/O std for streams and resources without caps ([#188](https://github.com/koblas/aglet/issues/188)) ([6fb9881](https://github.com/koblas/aglet/commit/6fb9881e629fa2d229d24c19e390cfba1b099942))
* **check:** run only test_ functions as tests, with E0802 and E0803 ([#235](https://github.com/koblas/aglet/issues/235)) ([3d9e1ef](https://github.com/koblas/aglet/commit/3d9e1ef796e3594e29d9333999c40f6f0e759160)), closes [#227](https://github.com/koblas/aglet/issues/227)
* **check:** say what interval was known and why in refinement errors ([#647](https://github.com/koblas/aglet/issues/647)) ([c6e3a31](https://github.com/koblas/aglet/commit/c6e3a315e6d79a2d2c30dfb01a998421a4ee29ee))
* **check:** settle an interface path's Self over all its arguments ([#576](https://github.com/koblas/aglet/issues/576)) ([7df2c06](https://github.com/koblas/aglet/commit/7df2c06c204b9a703c278a6b6caac513a84df64a))
* **check:** skip requires a call proves true, judge std requires ([#470](https://github.com/koblas/aglet/issues/470)) ([01dd9a5](https://github.com/koblas/aglet/commit/01dd9a5052b464d08a88df61e7cdd70c4b50021a))
* **check:** take Int indexes where the library returns Option or clamps ([#620](https://github.com/koblas/aglet/issues/620)) ([0e2355e](https://github.com/koblas/aglet/commit/0e2355ebc4691e328c56806b284368076d084591)), closes [#619](https://github.com/koblas/aglet/issues/619)
* **check:** track nested resource fields and resource type arguments ([#299](https://github.com/koblas/aglet/issues/299)) ([5d58736](https://github.com/koblas/aglet/commit/5d58736a61705762d9ac6d84e4c048742f921187))
* **check:** type expressions, literals, calls and statements ([#12](https://github.com/koblas/aglet/issues/12)) ([27c7862](https://github.com/koblas/aglet/commit/27c78622e3f88e88d876671aa718c15d3ededcd1))
* **check:** type generic refinements at their substituted base ([#515](https://github.com/koblas/aglet/issues/515)) ([82147f7](https://github.com/koblas/aglet/commit/82147f761833f5f3f74c069087fa36912f9c50da))
* **check:** type interface-path calls ([#23](https://github.com/koblas/aglet/issues/23)) ([b8ae999](https://github.com/koblas/aglet/commit/b8ae999568c81d9bbcd4de3a62ec606c31d7b52d))
* **check:** type std bodies and their interfaces ([#314](https://github.com/koblas/aglet/issues/314)) ([d7d0e8c](https://github.com/koblas/aglet/commit/d7d0e8c38d22784a4440d1b73c83c28be6f0530a))
* **check:** type std math, bytes and list; add E0260 and nested E0410 ([#112](https://github.com/koblas/aglet/issues/112)) ([cc823bd](https://github.com/koblas/aglet/commit/cc823bdf394b476758ed943d7802e3cefdb7dc15)), closes [#97](https://github.com/koblas/aglet/issues/97) [#105](https://github.com/koblas/aglet/issues/105) [#108](https://github.com/koblas/aglet/issues/108)
* **check:** type the I/O std and capability signatures ([#155](https://github.com/koblas/aglet/issues/155)) ([2906328](https://github.com/koblas/aglet/commit/29063288cfd09c0fc98fd2993b810b181dbfd675)), closes [#50](https://github.com/koblas/aglet/issues/50) [#74](https://github.com/koblas/aglet/issues/74) [#151](https://github.com/koblas/aglet/issues/151) [#146](https://github.com/koblas/aglet/issues/146) [#150](https://github.com/koblas/aglet/issues/150) [#152](https://github.com/koblas/aglet/issues/152) [#154](https://github.com/koblas/aglet/issues/154) [#153](https://github.com/koblas/aglet/issues/153)
* **check:** type the pure std and prelude methods ([#101](https://github.com/koblas/aglet/issues/101)) ([07bcfdf](https://github.com/koblas/aglet/commit/07bcfdf70665d5ec6b3ee206a876c7302025b6d8))
* **check:** type unlisted bounds at any root, find impls down a chain ([#483](https://github.com/koblas/aglet/issues/483)) ([6748e0b](https://github.com/koblas/aglet/commit/6748e0b84464b848e55f6b850d19916b29e9656d))
* **cli:** add agl api and api.agli interface files ([#90](https://github.com/koblas/aglet/issues/90)) ([435ed5e](https://github.com/koblas/aglet/commit/435ed5e982287f00b0fc322273b31fb630e8fa84))
* **cli:** add agl fix, applying each fix whole ([#327](https://github.com/koblas/aglet/issues/327)) ([9c6ec72](https://github.com/koblas/aglet/commit/9c6ec72cc2f35b7c1f654897eb2f11d97792b55f)), closes [#52](https://github.com/koblas/aglet/issues/52)
* **cli:** add agl guide, a checked language reference for models ([#597](https://github.com/koblas/aglet/issues/597)) ([023f466](https://github.com/koblas/aglet/commit/023f466e6216561cd3d6b98b6fafcc874b7505fc))
* **cli:** add agl query members, find, def, refs, callers and impls ([#650](https://github.com/koblas/aglet/issues/650)) ([4d5c392](https://github.com/koblas/aglet/commit/4d5c3921c15e000b03741c3dc6da06c349005cde)), closes [#632](https://github.com/koblas/aglet/issues/632) [#644](https://github.com/koblas/aglet/issues/644)
* **cli:** add agl run to run main with the real Io ([#596](https://github.com/koblas/aglet/issues/596)) ([5fa1ba4](https://github.com/koblas/aglet/commit/5fa1ba42f97ddd47bbc7d85131ef60a08c7e6cf3))
* **cli:** compile lists, maps, closures and floats with agl build ([#721](https://github.com/koblas/aglet/issues/721)) ([0eb96b7](https://github.com/koblas/aglet/commit/0eb96b7325d9ee860707418d4425a52af9ff94e5))
* **cli:** compile pure programs to native code with agl build ([#717](https://github.com/koblas/aglet/issues/717)) ([3276bd2](https://github.com/koblas/aglet/commit/3276bd245d41d09916e27e7bde54e268c4b5ce71)), closes [#707](https://github.com/koblas/aglet/issues/707) [#679](https://github.com/koblas/aglet/issues/679)
* **cli:** cover std, Io, tasks and channels in agl guide ([#604](https://github.com/koblas/aglet/issues/604)) ([ddd32d8](https://github.com/koblas/aglet/commit/ddd32d80523f572f566cf5f29432576d9fc74bdc))
* **cli:** describe agl run in agl guide ([#599](https://github.com/koblas/aglet/issues/599)) ([85cdcee](https://github.com/koblas/aglet/commit/85cdcee02a376c4709f3710dc04eca55e9c6c762)), closes [#587](https://github.com/koblas/aglet/issues/587)
* **cli:** free memory in compiled programs by reference counts ([#725](https://github.com/koblas/aglet/issues/725)) ([20257f1](https://github.com/koblas/aglet/commit/20257f1348ff5b39b3a25d0039dd524a80ffc3d8))
* **cli:** list the wire types of private and opaque types in api.agli ([#571](https://github.com/koblas/aglet/issues/571)) ([ca5f74f](https://github.com/koblas/aglet/commit/ca5f74f00ab31b4daa283aa75a94fa824ebb7635))
* **cli:** report canonical form only in agl check ([#622](https://github.com/koblas/aglet/issues/622)) ([77ccd7b](https://github.com/koblas/aglet/commit/77ccd7b608000f8343d8670c4e5ceea74c7aeb23))
* **cli:** run contract tests and generate every Data type in agl test ([#451](https://github.com/koblas/aglet/issues/451)) ([bbae24d](https://github.com/koblas/aglet/commit/bbae24de8a7c070670ec397e06f5e6dec0ff4605))
* **cli:** run doc-comment examples and t.forall generators in agl test ([#433](https://github.com/koblas/aglet/issues/433)) ([e3f9399](https://github.com/koblas/aglet/commit/e3f9399cec19d9d49e366cdd38f4cf2a6947774b))
* **cli:** run interface law tests in agl test ([#469](https://github.com/koblas/aglet/issues/469)) ([2fd265a](https://github.com/koblas/aglet/commit/2fd265a30498af1f3d1bcdbd69c2ebcc102a4d45))
* **cli:** run test functions with agl test ([#109](https://github.com/koblas/aglet/issues/109)) ([6efefd0](https://github.com/koblas/aglet/commit/6efefd053cb5fe0310165ff07a75812c8c55fd7b))
* **diag:** print diagnostic names instead of numeric codes ([#564](https://github.com/koblas/aglet/issues/564)) ([f376232](https://github.com/koblas/aglet/commit/f376232205c106f9b80d1d728dcd32308274003e))
* **fmt:** break an `if` used as a statement (F-22) ([1b09cd3](https://github.com/koblas/aglet/commit/1b09cd3cc268439f346967ecca75a65fdb529661))
* **fmt:** canonical clause order; drop -&gt; () from declarations ([6a395e1](https://github.com/koblas/aglet/commit/6a395e1e7d4376c96c6166da0b12ac58c4194563))
* **fmt:** drop a trailing valueless return in unit bodies ([#30](https://github.com/koblas/aglet/issues/30)) ([7924ccc](https://github.com/koblas/aglet/commit/7924ccc1ed880f69724ed7cbc240e77e839fa536))
* **fmt:** format doc-comment example bodies, check long ones linearly ([#452](https://github.com/koblas/aglet/issues/452)) ([978bd9b](https://github.com/koblas/aglet/commit/978bd9b554fc17017062a71b041bd268dce83805)), closes [#428](https://github.com/koblas/aglet/issues/428) [#432](https://github.com/koblas/aglet/issues/432)
* **fmt:** keep single blank lines, collapse runs (F-1) ([2e8ba90](https://github.com/koblas/aglet/commit/2e8ba90ae376158fb08c09799fc64c9d5a6bb120))
* **fmt:** leave code rewrites to agl fix ([#646](https://github.com/koblas/aglet/issues/646)) ([be552b2](https://github.com/koblas/aglet/commit/be552b2fe3d1be35096a2549f9c42c736136f8c2))
* **fmt:** phase A — doc IR, printer, self-check, E0010, agl fmt ([0f583c7](https://github.com/koblas/aglet/commit/0f583c75a6f7ebf152582148350777d2d653d111))
* **fmt:** phase B — chains, parens, full layout ([f4b4465](https://github.com/koblas/aglet/commit/f4b44657e2d0f1a117a6d1a177356641a6c115a9))
* **fmt:** phase C — spec examples, sweep, stress tests, decisions ([a169e00](https://github.com/koblas/aglet/commit/a169e0093e73bb3e8b776af608f1c02bc6fe8a54))
* **fmt:** readability rulings for sums, arms, lists and `if …?` ([559734d](https://github.com/koblas/aglet/commit/559734d1d50f97b7288e7229fdce0ddd3a31ac38))
* **interp:** add return traces and agl test --seed and --explore ([#268](https://github.com/koblas/aglet/issues/268)) ([d1eda94](https://github.com/koblas/aglet/commit/d1eda941ee954d7708e518f3fe8d144bc4753943))
* **interp:** add std.rand with Secure and Seeded generators ([#182](https://github.com/koblas/aglet/issues/182)) ([172dc5e](https://github.com/koblas/aglet/commit/172dc5eff91fc2fece60f288176467da74feee54))
* **interp:** dispatch interface calls per instantiation ([#144](https://github.com/koblas/aglet/issues/144)) ([f47107d](https://github.com/koblas/aglet/commit/f47107df51e560ee9bc275bd899d409358c83d13))
* **interp:** run closures and lazy sequences ([#134](https://github.com/koblas/aglet/issues/134)) ([43080d7](https://github.com/koblas/aglet/commit/43080d7f9c0f64d128ac14561d9fcc70de07b68d))
* **interp:** run connections, listeners and serve loops in agl test ([#224](https://github.com/koblas/aglet/issues/224)) ([8aaf340](https://github.com/koblas/aglet/commit/8aaf34027fb048b41fdccd3153f1535aa59352ce))
* **interp:** run foreign handles and their release in agl test ([#373](https://github.com/koblas/aglet/issues/373)) ([358dda2](https://github.com/koblas/aglet/commit/358dda252ed1d9acb2eac3e908736bba72782c48))
* **interp:** run foreign stand-ins, second worlds and a step budget ([#321](https://github.com/koblas/aglet/issues/321)) ([2d91102](https://github.com/koblas/aglet/commit/2d9110236fd8f0d26c17e57e0d05287fff0a2261))
* **interp:** run http and testing.host on the simulated network ([#220](https://github.com/koblas/aglet/issues/220)) ([57bab97](https://github.com/koblas/aglet/commit/57bab979fff0f90dc39e84924da264e1537ebcbf))
* **interp:** run select, Group.lines and Group.chunks under simulation ([#215](https://github.com/koblas/aglet/issues/215)) ([dc88317](https://github.com/koblas/aglet/commit/dc883177e58455c346139cab6d75d871ad1b6188))
* **interp:** run std methods and text formats in agl test ([#125](https://github.com/koblas/aglet/issues/125)) ([d69cc5e](https://github.com/koblas/aglet/commit/d69cc5ea66d7e2c2a0ac7ffadfba98cd349e698d))
* **interp:** run std.json encode, decode and parse in agl test ([#169](https://github.com/koblas/aglet/issues/169)) ([9a82142](https://github.com/koblas/aglet/commit/9a82142eb071ea91494766035be2f178bfd45534))
* **interp:** run stream makers as values and keep pipe loops linear ([#297](https://github.com/koblas/aglet/issues/297)) ([01fe32b](https://github.com/koblas/aglet/commit/01fe32bc4c8b6c25f14ccc390fd18eaee19b448f))
* **interp:** run streams, defer and self-release on simulated io ([#206](https://github.com/koblas/aglet/issues/206)) ([4d8b11e](https://github.com/koblas/aglet/commit/4d8b11e0c25774a4d12062f87b786fcb49030141))
* **interp:** run tasks, groups and channels under simulation ([#212](https://github.com/koblas/aglet/issues/212)) ([7024973](https://github.com/koblas/aglet/commit/702497312728b25bce769041094ad7091025c5ae))
* **interp:** run time, fs, console, env, log and rand on simulated io ([#164](https://github.com/koblas/aglet/issues/164)) ([be0a18a](https://github.com/koblas/aglet/commit/be0a18ad15e2ee5a6fff245117151bbc35ae4f1d)), closes [#161](https://github.com/koblas/aglet/issues/161)
* **interp:** trap on overflow and limits, and report traps in agl test ([#141](https://github.com/koblas/aglet/issues/141)) ([fd0273a](https://github.com/koblas/aglet/commit/fd0273a1fba9c165e849750e9a08d27e6e8ef82b))
* **lexer:** block closes on its last content line, strips shared indent ([6a395e1](https://github.com/koblas/aglet/commit/6a395e1e7d4376c96c6166da0b12ac58c4194563))
* **lexer:** constant "…" literals, f"…" interpolation and """ blocks ([6a395e1](https://github.com/koblas/aglet/commit/6a395e1e7d4376c96c6166da0b12ac58c4194563))
* **lexer:** remove duration literals; write time.ms(800) instead ([6a395e1](https://github.com/koblas/aglet/commit/6a395e1e7d4376c96c6166da0b12ac58c4194563))
* **parser:** add loop labels and the bare for loop ([#238](https://github.com/koblas/aglet/issues/238)) ([45297bf](https://github.com/koblas/aglet/commit/45297bfdeffba86e0de29c38c915fcf889b90b18))
* **parser:** agl parse, check runs the parser, spec-example corpus (phase C) ([cfdd098](https://github.com/koblas/aglet/commit/cfdd098cc681ddc1acbfa35bdc65d419e1c44df9))
* **parser:** guard let, deprecated use and the unit pattern ([6a395e1](https://github.com/koblas/aglet/commit/6a395e1e7d4376c96c6166da0b12ac58c4194563))
* **parser:** lossless CST parser for DOC-SPEC 2 (phase A) ([0acbf78](https://github.com/koblas/aglet/commit/0acbf7850740c2e8d5f2b47794624d3ffa8afa42))
* **parser:** parse defer, select and requires on resource types ([#181](https://github.com/koblas/aglet/issues/181)) ([19ed9c6](https://github.com/koblas/aglet/commit/19ed9c668263808b3680399198bdfa34949b5711))
* **parser:** recovery, syntax diagnostics and foreign idioms (phase B) ([6397f91](https://github.com/koblas/aglet/commit/6397f910035e901330ff9d01d47ea0b2d0ab3199))
* report self outside a receiver, fix literal-list loops and E0051 ([#441](https://github.com/koblas/aglet/issues/441)) ([48e2389](https://github.com/koblas/aglet/commit/48e23899dc70bd632b9e4686d0c1c125fb8ed1b4))
* **syntax:** require an explicit end on ranges between two bounds ([#610](https://github.com/koblas/aglet/issues/610)) ([4faadbd](https://github.com/koblas/aglet/commit/4faadbd2edd00212643ac1a63a1be16d66c1678f))
* **syntax:** write deprecated, noalloc and budget as attributes ([#654](https://github.com/koblas/aglet/issues/654)) ([fa5f7ed](https://github.com/koblas/aglet/commit/fa5f7eddf07a35399088a7f0158aa0ff920aaa90))


### Bug Fixes

* **check:** accept a != 0 guard on an integer divisor ([#691](https://github.com/koblas/aglet/issues/691)) ([5581538](https://github.com/koblas/aglet/commit/5581538ab26c7ff3dcf4d22fecd159398814a2c3))
* **check:** cover every copy of a reported lambda parameter ([#417](https://github.com/koblas/aglet/issues/417)) ([4b1350c](https://github.com/koblas/aglet/commit/4b1350cb7fad4144d7d91bfb0a5054ff33779be0))
* **check:** drop E0161's fix on Result bindings, report bare E0210 ([#401](https://github.com/koblas/aglet/issues/401)) ([6d20abc](https://github.com/koblas/aglet/commit/6d20abc576e4d5636bf5b7ced14089bd9ae1d1a5))
* **check:** drop repeated diagnostics and reject growing generic types ([#267](https://github.com/koblas/aglet/issues/267)) ([450f902](https://github.com/koblas/aglet/commit/450f902893870c236be6ba043bac3467a07fe073))
* **check:** end the hang on growing types and speed up long chains ([#255](https://github.com/koblas/aglet/issues/255)) ([d656356](https://github.com/koblas/aglet/commit/d656356bb0e0adf994e93114c6513af9635dce77))
* **check:** find deeper instantiation cycles and give lambdas own frames ([#415](https://github.com/koblas/aglet/issues/415)) ([88ee8e9](https://github.com/koblas/aglet/commit/88ee8e95094ef2e47d7d2fe871935c55f9c73b07))
* **check:** follow decode reach through calls on interface bounds ([#463](https://github.com/koblas/aglet/issues/463)) ([4f72266](https://github.com/koblas/aglet/commit/4f7226686c74b6fd1e7e1e24a39eaab7afc74fe9)), closes [#442](https://github.com/koblas/aglet/issues/442)
* **check:** infer a type argument from a refined container argument ([#561](https://github.com/koblas/aglet/issues/561)) ([aaaeb46](https://github.com/koblas/aglet/commit/aaaeb465fffa9ed2e0483214bf051633383255b6))
* **check:** join a refinement with its base in if, match and lists ([#283](https://github.com/koblas/aglet/issues/283)) ([81b5d9b](https://github.com/koblas/aglet/commit/81b5d9b02361bd389a9b1e5a59276e7991a7b19c))
* **check:** judge bad-bound taint and poisoned generic bounds precisely ([#385](https://github.com/koblas/aglet/issues/385)) ([1541a09](https://github.com/koblas/aglet/commit/1541a09c036b59484a500ecc9bf264bd1da7ddd3))
* **check:** keep a branch literal open until its join closes ([#532](https://github.com/koblas/aglet/issues/532)) ([050fa8c](https://github.com/koblas/aglet/commit/050fa8ca0b697cb4db5f2183ec3a503e43958f3e))
* **check:** lower hand-built traps and raise generic instance limits ([#396](https://github.com/koblas/aglet/issues/396)) ([807aa6b](https://github.com/koblas/aglet/commit/807aa6ba1f375a86cd73ccfede4b7d16cf349c83))
* **check:** mark context-typed inline migrations as review fixes ([#657](https://github.com/koblas/aglet/issues/657)) ([9a5bd8e](https://github.com/koblas/aglet/commit/9a5bd8e76229bd11ac42a006bfc2caa6b428cf83))
* **check:** narrow a while body by its loop condition ([#695](https://github.com/koblas/aglet/issues/695)) ([e30fd31](https://github.com/koblas/aglet/commit/e30fd31eaa127329f3adae5ac145d89f056c0855)), closes [#689](https://github.com/koblas/aglet/issues/689)
* **check:** reject Self outside an impl or an interface ([#690](https://github.com/koblas/aglet/issues/690)) ([9c6491b](https://github.com/koblas/aglet/commit/9c6491b5cc416f9b00fc67df162a30ee49e02165))
* **check:** report cycles via dependency calls, run generic owner calls ([#510](https://github.com/koblas/aglet/issues/510)) ([15c24b0](https://github.com/koblas/aglet/commit/15c24b0aec81a0a191b454da5a87fa6354bbf229))
* **check:** report requires values taken apart and resource params ([#397](https://github.com/koblas/aglet/issues/397)) ([a4ec491](https://github.com/koblas/aglet/commit/a4ec4913fe0c36133ae7cec4ebc062641ec13305))
* **check:** run members of chained refinements, type unlisted bounds ([#464](https://github.com/koblas/aglet/issues/464)) ([d945a2d](https://github.com/koblas/aglet/commit/d945a2d65ed7f1fe1179d1ab7c3d1245514de80b))
* **check:** track unbound requires values and maybe-resource params ([#412](https://github.com/koblas/aglet/issues/412)) ([9170331](https://github.com/koblas/aglet/commit/917033197b6c2ad6f7dd2dbf952ce72e5c982f6b))
* **check:** type an endless for loop with no break as Never ([#694](https://github.com/koblas/aglet/issues/694)) ([2501d4c](https://github.com/koblas/aglet/commit/2501d4cc0b0440c0fc6b7dee587e25e584452427))
* **check:** type lambda leaves after a list, if or match join settles ([#581](https://github.com/koblas/aglet/issues/581)) ([a3274c5](https://github.com/koblas/aglet/commit/a3274c5c7bbe3c3bfc40004a40383ad55e537bd7))
* **check:** type tuple-pattern lambda parts decided by a generic call ([#608](https://github.com/koblas/aglet/issues/608)) ([ecb48a4](https://github.com/koblas/aglet/commit/ecb48a4d50482ea14d8e4fa34745af669b353351)), closes [#595](https://github.com/koblas/aglet/issues/595)
* **check:** use call-arguments-mismatch for old() arity ([#639](https://github.com/koblas/aglet/issues/639)) ([e8c3194](https://github.com/koblas/aglet/commit/e8c31941af366fb93d7a8b4534899ea62e35615a))
* **devenv:** run agl and docs on the current checkout ([#5](https://github.com/koblas/aglet/issues/5)) ([0c2e07d](https://github.com/koblas/aglet/commit/0c2e07d79b5de52351c9f3de289730c27d14dd64))
* **fmt:** code-review fix pass (S1–S9, R1–R11) ([7bc2eb5](https://github.com/koblas/aglet/commit/7bc2eb5465c466b396bebb579a6030f3bb0c9238))
* **fmt:** keep parens that start a refinement union; prefix minus by node ([f85ff97](https://github.com/koblas/aglet/commit/f85ff976bd6e67f9f45aef75032e555e419d03d4))
* **fmt:** measure a later group only up to its first break ([e524df2](https://github.com/koblas/aglet/commit/e524df226df8d9aa14086cedb20093d3ed28b28a))
* **fmt:** review fix pass for F-1 and F-22 ([4f289c9](https://github.com/koblas/aglet/commit/4f289c9741a32d016a4b6a95b4c93c34ac1e01d5))
* **fmt:** round-2 review fixes for the readability rulings ([33be53f](https://github.com/koblas/aglet/commit/33be53f5ef961747ed94bd0be17ef603de86edda))
* **fmt:** space after len and none before a parenthesised range end ([#508](https://github.com/koblas/aglet/issues/508)) ([c794e2b](https://github.com/koblas/aglet/commit/c794e2b5dd18250b726b1d1701ed3b764b87e37e))
* **interp:** check refinement ranges where values enter them ([#254](https://github.com/koblas/aglet/issues/254)) ([361706e](https://github.com/koblas/aglet/commit/361706ec42ef1d8624c97c5fe49110ee86f02156))
* **interp:** move mut arguments into the callee instead of copying ([#526](https://github.com/koblas/aglet/issues/526)) ([8f5171e](https://github.com/koblas/aglet/commit/8f5171e21480eee7b3e6ac0194d713ca04ab95a2)), closes [#500](https://github.com/koblas/aglet/issues/500)
* lay out comments near fn bodies and harden agl fmt and agl api ([#243](https://github.com/koblas/aglet/issues/243)) ([f206178](https://github.com/koblas/aglet/commit/f2061781ced78023c04f2c140a1ecd834adb01a3))
* **lexer:** fix pass for the first lexer review ([995c2ea](https://github.com/koblas/aglet/commit/995c2ea99b87fdad3c9615d8ce98a1e4f2c03518))
* **lexer:** round-2 review findings ([a8d486f](https://github.com/koblas/aglet/commit/a8d486f04c6c96219ca2548d03b2258f575456b0))
* **parser:** code-review fix pass (S1–S12, R1–R10) ([9dd5f32](https://github.com/koblas/aglet/commit/9dd5f32d72a65fb5b59fb5cf716478beaafabf83))
* **parser:** find the body missing its brace in more indent shapes ([#394](https://github.com/koblas/aglet/issues/394)) ([032a7b3](https://github.com/koblas/aglet/commit/032a7b3a1b326d763f8f99c6e38dd51769b5f04c))
* **parser:** find the nested body that is missing its closing brace ([#329](https://github.com/koblas/aglet/issues/329)) ([544d4e7](https://github.com/koblas/aglet/commit/544d4e7f0d967264371c7f50acbd8ce536c97c66))
* **parser:** pair braces past balanced items, report lost brackets ([#407](https://github.com/koblas/aglet/issues/407)) ([cbb0f8e](https://github.com/koblas/aglet/commit/cbb0f8ef54182c3339e046e7b8ea2047a69c3610))
* **parser:** report unclosed bodies a skip or an arm error hid ([#359](https://github.com/koblas/aglet/issues/359)) ([1b49bca](https://github.com/koblas/aglet/commit/1b49bcabfe69822ad712617be22fa54a3816b4ec))
* **parser:** skip balanced middle items, report lexer-held brackets ([#419](https://github.com/koblas/aglet/issues/419)) ([c276503](https://github.com/koblas/aglet/commit/c276503399000fba8d195128616bf0fec4d0a5e4))
* **parser:** stop an unclosed body from swallowing the file ([#252](https://github.com/koblas/aglet/issues/252)) ([3affe45](https://github.com/koblas/aglet/commit/3affe458285455280a16ea7ce0446b8ba5de119d))
* survive a closed output pipe and close interpreter trap gaps ([#276](https://github.com/koblas/aglet/issues/276)) ([ea4472e](https://github.com/koblas/aglet/commit/ea4472e05146b8b3b1a532ac2a9776a7ac9e2d63))


### Performance

* **check:** index diagnostic spans and cache block guards ([#506](https://github.com/koblas/aglet/issues/506)) ([ec99c11](https://github.com/koblas/aglet/commit/ec99c11695826994fe264b9c268c0957b0bda41b))
* **interp:** flatten seq chains and stop copying for-loop collections ([#384](https://github.com/koblas/aglet/issues/384)) ([d8af12e](https://github.com/koblas/aglet/commit/d8af12e9c9d4a5a9882ca7a44540584d7278e729))
* **interp:** index non-ASCII strings and share chain queues ([#402](https://github.com/koblas/aglet/issues/402)) ([fd2f4fc](https://github.com/koblas/aglet/commit/fd2f4fc7e5d27f4ce4cee7600cfdbc7eb4d2f776))
* **interp:** keep map and set entries in sorted chunks ([#426](https://github.com/koblas/aglet/issues/426)) ([dd28ffa](https://github.com/koblas/aglet/commit/dd28ffa3bdfe1e4973e5c5ae8423f5fbc9ee248e))
* **interp:** skip the drop walk for values that hold no other value ([#504](https://github.com/koblas/aglet/issues/504)) ([92d1346](https://github.com/koblas/aglet/commit/92d1346b043b9e1f62add8a4eaa9735a763a215a))


### Refactoring

* rename Text to String and std.text to std.string ([6a395e1](https://github.com/koblas/aglet/commit/6a395e1e7d4376c96c6166da0b12ac58c4194563))


### Documentation

* add keyword reference and concurrency tour lessons ([#658](https://github.com/koblas/aglet/issues/658)) ([1b419bc](https://github.com/koblas/aglet/commit/1b419bccf497329ee655c568c91a1fc105e7d360))
* add tour, feature pages, grammar and diagnostic reference ([#656](https://github.com/koblas/aglet/issues/656)) ([b413d76](https://github.com/koblas/aglet/commit/b413d76b6a8a9ab01bd7e299847eb0f0a21e7213))
* add user documentation site ([#3](https://github.com/koblas/aglet/issues/3)) ([a99712d](https://github.com/koblas/aglet/commit/a99712d2cca8d3a81d167a57846eb8dfed5ff64e))
* bring status and toolchain pages to spec rev 208 ([6a395e1](https://github.com/koblas/aglet/commit/6a395e1e7d4376c96c6166da0b12ac58c4194563))
* **cli:** add a reference page for each command ([#671](https://github.com/koblas/aglet/issues/671)) ([584f2cf](https://github.com/koblas/aglet/commit/584f2cf3d77867760d254b8b4b2664b147ab4064))
* **cli:** show labelled constructor calls in the guide ([#688](https://github.com/koblas/aglet/issues/688)) ([8627769](https://github.com/koblas/aglet/commit/8627769ffe888c955aa88505cde69e53f87ef24c))
* **design:** 002 code-review findings ([938bffb](https://github.com/koblas/aglet/commit/938bffbdd05f03d94cd1b0e9bf181e528499cea7))
* **design:** 002 parser round-2 review fixes ([289dd19](https://github.com/koblas/aglet/commit/289dd19f7f32470ccd683398e52817fd5818866b))
* **design:** 003 formatter draft ([afa6876](https://github.com/koblas/aglet/commit/afa6876bc696fbb73d2651a4a3738b0fd2527989))
* **design:** 003 formatter reviewed (round 2 fixes) ([99371a2](https://github.com/koblas/aglet/commit/99371a234906f4e33ca4cae376f8154105298910))
* **design:** 003 formatter, round-1 review fixes ([e830ede](https://github.com/koblas/aglet/commit/e830edeb46cea083bd40c61cc5bb90656a329c0d))
* **design:** draft 002 parser ([cee3903](https://github.com/koblas/aglet/commit/cee39032845035b7143dcd7e361669a64ee4dbd1))
* **design:** revise 002 parser after design review ([2b55dc8](https://github.com/koblas/aglet/commit/2b55dc8c865603122fb4d58820f19b2a15dfe1ca))
* **language:** add ranges page and docs skill ([#652](https://github.com/koblas/aglet/issues/652)) ([0548ee7](https://github.com/koblas/aglet/commit/0548ee77a9376535da4332a00bb819760a8ba6d2))
* parser slice designed and reviewed ([4dcbd87](https://github.com/koblas/aglet/commit/4dcbd87d27316a860de0d4f74129ea03575781df))
* **parser:** decisions P-1..P-21, no-recursion rule ([9208023](https://github.com/koblas/aglet/commit/92080232475fec4e1e7181b62cc96dfc78b16f5f))
* **parser:** slice 002 built; deferred D1, D2 ([158bc08](https://github.com/koblas/aglet/commit/158bc08646e03e562392d5b91492ec141796aa59))
