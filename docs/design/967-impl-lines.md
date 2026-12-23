# 967: top-level methods and one-line impls

**Implements:** DOC-SPEC 2 (grammar), 3 (interface file), 5 (methods, constants), 6 (conformance, coherence, visibility, conditional implementations), rev 877. **Issue:** #967. **Status:** reviewed

## Scope

A method, associated function or constant is a top-level item that names its type: `fn Pair<T: Show>.show(self)`, `let Money.zero: Money`. `impl I for T` is one line. The block form is an error with one report per block, and `agl fix` rewrites it.

One PR. Any split leaves `main` accepting two forms, or none. Reviewers get separate commit ranges: compiler, mechanical conversion, hand edits.

Not here: #964, methods on one instance of a generic type.

## Design

**Syntax (`agl-syntax`).** New node `Owner` (`Upper [TypeParams]`), first child of a `FnDecl` or `ConstDecl` that names a type. Its parameters hang off it, so `tparam_names(FnDecl)` still gives the function's own. A constant's owner takes no parameters. A qualified owner (`fn other.Order.total`) is parsed for recovery, so the checker reports it as misplaced. `ImplDecl` keeps its two types. A `{` after the header is parsed as today's members (recovery PR-1 unchanged) and reported once by the parser, at the header, as `syntax-impl-block-forbidden`; so is a header with no `for`. A file with one is a file that does not parse: `agl fmt`, `agl query` and a dependency refuse it as they refuse any syntax error, and the later passes do not run, so nothing cascades.

**Items (`agl-check/src/items.rs`).** `Item.owner` of a method is its `Owner` node. `owner_scope` builds the parameters and `Self` from that node: `Self` is the type applied to the owner's parameters, position by position, under whatever names the owner gives them. `ItemTable::methods` is filled from top-level items of every file of the module. `ImplFor` holds only the line. `Self` stays legal in a method, as in an interface (amends SF-1).

**One lookup.** A type has one item per name, and a method's name is unique along a refinement chain. Items without a receiver are outside the chain rule: a refinement's type path never reaches its base's (DOC-SPEC 12), so `Port.parse` and `Int.parse` never meet. Member lookup on a concrete type is: the method of the nearest level of the refinement chain, else the std listing's, else the built-in operator and `show` method. No interface takes part, so `Found::Iface`, the forced and hidden interface paths, and their guards are deleted, not left unreachable. A type parameter looks at its bounds: two bounds that declare the name with equal signatures (`Self` and arguments put in) are one candidate, others are `call-method-ambiguous`. A union still needs an `impl` line on every member (UN-4), and is never ambiguous when the signatures agree.

**Conformance (`types/impls.rs`).** For each member the interface declares, `Env::serving(entry, member)` looks the member up on the line's target and gives one of: a package item (any file of the type's module; a method from any level of the chain, an associated function from the target's own level only), a std listing's signature, or a built-in method. A target that is a type parameter (`impl<T: Show> Loud for T`) has the methods of its bounds. A tuple, function type or `()` has none. The check compares signatures with the target's arguments put for the owner's parameters, then checks that each owner parameter's bounds follow from the line's bounds. `ImplEntry` keeps the resolved map, so its readers (`laws`, `inst_cycle`, `capture`, `consts`, `api/graph`, `requires`, `reach`, `marker`) read one source.

**Dispatch (`lower/mono.rs`).** A call through a bound at concrete `t` runs what the applicable `impl` line resolved, so a base's line serves its refinement (IV-22b). `through_impl` binds the method's owner parameters by matching the owner type against `t` or a level of its chain. A std listing's method has no `Item`: `Target` gains a case that lowers to the same native call as `x.len()`, in both back ends.

**`Served` set.** The package methods that an `impl` line relies on. Rules that exempted or judged "a function of `impl I for T`" now ask it: T-11 (positional duplicates), TN-2 (`test_` names), MC-10 (`take self`), IM-10 and CP-5 (`requires`), MD-1 (`@deprecated`). Each reports once per method, however many interfaces rely on it. IM-7's exemption from `name-private-type-exposed` goes: a `pub` method is a `pub` item, and `impl Conv<Secret> for Coin` shows a private type.

**Readers that fail silently.** These test a parameter's or a method's owner against `ImplDecl` and compile unchanged: `infer/capture.rs:173, 375, 1015-1021, 1076, 1116`, `env.rs:2055, 2338`, `infer.rs:6194`, `doc_examples.rs` (`item_name`), `cache/key.rs:108`, and every other hit of `ImplDecl` in `agl-check`. Each must be read and moved to `Owner`.

**Interface files.** A type's `pub` members follow it, then its `impl I for T` lines. A member of a type without parameters keeps section 13's notation. A member of a generic type prints its owner, `fn Pair<T: Show>.show(self) -> String` and `Pair<T>.of(left: T, right: T) -> Pair<T>`, because its bounds are part of its contract and `--diff` must see them change. The std listings write `fn Int.abs(self) -> Natural` and `Int.parse(text: String) -> Option<Int>` in full on every line, and no line depends on a header above it (amends SL-1, SL-16).

**The rewrite (`agl-check/src/old_impl.rs`).** A pass in `run_program` over the parsed units, run when the only syntax errors in the package are old blocks. Duplicates and interface visibility need the whole module, so the parser cannot do it. It adds a safe fix, or a reason, to each parser report. The edits are small, so comments, attributes and doc comments stay where they are: the header and braces go, each member gets its owner (`fn show` to `fn Pair<T: Show>.show`), lines lose one indent unless they start inside a string token, and the `impl` line goes after the last member. A member of an interface block gets `pub` when the interface and the type are both `pub`. An empty inherent block is deleted, and its comments stay. The format fix of the next pass settles the layout.

It refuses, and the report says why, when:

- the type is not declared in this module, or is built in, a tuple, a function type, or a type parameter: a module cannot add a method to it, so wrap it in a newtype;
- the type's arguments are not distinct parameters of the block (`Holder<Int>`, `Pair<T, T>`);
- two members of the type share a name, in any block or file, or two methods do along its refinement chain, std and built-in methods of the base included, or a refinement declares `of`; every block that takes part is refused and names the other;
- the block is `impl Data` or `impl Json`, has a member the interface does not declare or a member that is one of its laws, or a constant in a generic block names the block's parameters or `Self`;
- a member that must become `pub` has a private type in its signature;
- a parameter of the block is not used by the type;
- another syntax error in the package hides what the rewrite needs to know.

## Errors and recovery

| Code | Where | Note |
| --- | --- | --- |
| `syntax-impl-block-forbidden` (new) | the header | one per block, nothing else from its members |
| `type-method-misplaced` (new) | the owner's name | a type of another module, or a built-in type. The body is not checked. The name stays known, so a call of it or an `impl` line that relies on it reports nothing |
| `type-method-duplicate` (new) | the later item's name; the refinement's, for two levels | the first serves. Also against a std or built-in member of the base, and a refinement's built-in `of`. An `impl` line that relies on it says nothing more |
| `type-impl-member-private` (new) | the interface in the `impl` | safe fix adds `pub` when the method is in the same file |
| `type-impl-member-missing` | the interface | also when the method's bounds do not follow, naming the bound |
| `type-impl-signature-mismatch` | the interface | was at the member (IM-13); the method is related information |
| `name-interface-private`, `type-impl-pub-forbidden`, `type-associated-function-ambiguous`, `type-impl-member-unknown`, `type-impl-law-forbidden` | removed | no program can reach them. `agl explain` says they are retired, if the registry has a way to say so |
| `type-impl-parameter-unused` | kept | for the line; `impl<T> Conv<T> for Coin` still needs it. An owner's parameter cannot be unused |

An unknown owner is `name-type-unknown`; an interface as owner is reported as IM-8 does; a wrong count of owner parameters is `type-argument-count-mismatch`, at the owner. An owner parameter must meet the type's own bounds, as at every other use of the type (`type-bound-not-satisfied`).

## Spec gaps

| Id | Question | Reading |
| --- | --- | --- |
| IL-1 | Code for the old block | `syntax-impl-block-forbidden`, as DOC-SPEC 14 has none |
| IL-2 | A private method of another module's type, relied on by a private interface ("Where either is private, a private method is enough") | Enough only in the type's own module; elsewhere `type-impl-member-private`. The literal text would let any module call another's private method. **Ruled by the user (23 December 2026, #972).** DOC-SPEC 6, "Visibility of a conforming method", still needs the limit added |
| IL-2b | "The safe fix adds `pub`" when the method is in another file | An edit names no file, so the fix is offered only within one; the message names the method's file |
| IL-3 | A std or built-in member of a refinement's base | A method counts as a level of the chain: `fn Pct.clamp(self)` on `Int in 0..=100` is a duplicate; `Pct.parse` is not, having no receiver. The built-in `of` is a duplicate at every refinement (amends VA-9) |
| IL-4 | A private base method in another module | Counts: the rule names no exception |
| IL-5 | Blanket line `impl<T: B> I for T` | `T`'s methods are those its bounds declare |
| IL-6 | A shipped `impl` line and a method in a test file | The method does not ship, so it is missing |
| IL-7 | An interface path to an associated function | An error with the type path as its fix; no fix where the type cannot be named, or where the type path would not check: `Many.many(xs)` with `xs: List<LongWord>` served at `Word` has no spelling left but converting the argument (amends IP-6, IV-22h, IV-22k to IV-22n) |
| IL-8 | `@deprecated` or `requires` on a method an `impl` line relies on | `name-impl-deprecation-forbidden` and `contract-impl-requires-forbidden` stay, at the attribute and the clause, once per method (MD-1, IM-10); at the `impl` line when the method is another package's |
| IL-9 | A generic owner in `api.agli` | The owner is printed |
| IL-10 | Contract test names | `<module>.<Type>.<method>.contract`; one method may serve two interfaces (amends TG-4) |
| IL-11 | `fn Pct.show` with `impl Show for Pct` | The duplicate method is the one report. A line alone is `type-impl-duplicate` |
| IL-12 | Blank lines | One between items, `impl` lines included (DOC-SPEC 14). The example in section 6 with none is not canonical |

Retired in `docs/decisions.md` by a new section, rows left in place: IM-7, MB-3, MB-7, MB-9, MB-16, IP-3, SB-6c, IV-22f. Amended: MB-5, MB-8, IP-4, IP-6, IM-13, SB-1b, SB-6, SB-6b, IV-22h, IV-22k to IV-22n, UN-16, VA-9, API-1 to API-3, SL-1, SL-16, TG-4, SF-1, RS-21, TN-2, TS-10.

## Conformance plan

New cases (numbers from `next-case.sh`):

| Case | Pins |
| --- | --- |
| `check/0-methods-on-type` | methods, associated functions, constants, generic owners with bounds, renamed owner parameters, `Self`; methods across files |
| `check/0-impl-lines` | one method for two interfaces, conditional, deeper level, private either side, std and blanket targets, two bounds of one signature |
| `check/1-method-misplaced`, `1-method-duplicate`, `1-method-duplicate-chain`, `1-owner-parameters` | the codes above |
| `check/1-impl-line-conformance`, `1-impl-member-private`, `1-impl-bounds-not-met` | missing, mismatched, private, private in another module, bounds, test-file method |
| `check/1-newtype-base-methods` | a newtype lacks its base's methods; `.value` reaches them (in the accepting case) |
| `check/1-impl-block`, `parse/1-impl-block` | one report per block, no cascade, unclosed block |
| `fix/0-impl-blocks` | comments, attributes, doc comments, visibility, block strings, generics, constants, empty blocks |
| `fix/1-impl-block-refused` | each refusal and its reason |
| `fmt/0-methods-and-impl-lines` | layout, long owner |
| `api/0-method-owners` | generic owners, `impl` lines, `--diff` on a changed bound |
| `agl-run/0-impl-lines`, `test/0-impl-lines` | dispatch to a package, deeper-level, std and built-in method in both back ends; laws; one method under two interfaces |

`check/0168` and `check/1588` (FL-26, capability storage) keep the same codes.

**Conversion.** `main`'s `agl` binary is kept. Sources are converted without `UPDATE_EXPECT`. For `run`, `agl-run` and `test`, `main`'s expected output is the oracle: only line and column numbers and IL-10's names may differ. For `check`, the codes of each case are compared before blessing. Every case whose codes change is listed below with its reason.

## Cases changed by hand

The rewrite converted most cases and refused 334 blocks. A case not listed here kept its codes, with new positions or wording only. Numbers are of `check/` unless a kind is given.

**Deleted, the rule is gone:** 0027, 0045, 0105, 0111, 0126-interface-path-self-settled-over-arguments and 1429 (interface paths to methods, hiding, forced paths); 1067 (1607 covers it); 1079 (`pub` in an `impl`; 1612 covers visibility).

**Rewritten under a new name:**

| Case | Now pins |
| --- | --- |
| 0033-bound-cycle, now 1650-blanket-cycle-proves-nothing | A cycle of blanket lines proves nothing (IL-17), so the calls it accepted are `type-bound-not-satisfied`. It also takes in 1623-impl-cycle-lacks-member |
| 0102-chained-refinement-base-line | One base method serves two interfaces, two and three levels down |
| 0107-refinement-base-method-serves-interface | A library method of the base serves a refinement's line |
| 0108-refinement-self-param, 0116-refinement-nested-self | `Self` arguments through the type path and through a bound |
| 0122-cross-module-refinement-type-path, 0127-refinement-type-path-function-self, 0128-generic-refinement-type-path | The type path, now the only spelling of what a forced path said |
| 1280, 1281-test-method-in-test-file | `fn Test.twice(self)` is `type-method-misplaced`; an empty block has no equivalent |
| 1297-cycle-through-bound-call | The constant reaches the method through a bound, since a path is an error itself |
| 1316-refinement-base-members | Hiding gave an ambiguity; a line that relies on `String.len` now has a signature mismatch |
| 1427-refinement-type-path-method | One report fewer: no method is hidden |

**Codes changed:**

| Case | Change | Why |
| --- | --- | --- |
| 1037 | `name-item-duplicate` to `type-method-duplicate` | Two `Crate.depth` |
| 1064, 1088, 1092 | Ambiguity only where the signatures differ | IL-13. 1064 no longer has `type-associated-function-ambiguous`, which is retired |
| 1065 | `name-interface-private` to `name-member-private` | Retired |
| 1074, 1077, 1131, 1138, 1347, 1406 | Path reports became `call-method-receiver-missing` | An interface path to a method is itself the error |
| 1076 | One more `type-bound-not-satisfied` | An owner's parameters must meet the type's bounds |
| 1082, 1199 | Member-unknown, law and `pub` reports gone | A line has no members |
| 1097 | One `type-value-mismatch` fewer | Its forced path moved to 1064 |
| 1083 | Three `type-impl-misplaced` gone, one `type-impl-member-missing` new | 1606 covers methods on foreign types |
| 1084 | The associated-function clash is gone | One function serves both |
| 1105 | One more `test-integration-item-forbidden` | The method moved from `Int` to a package type |
| 1132 | Four `resource-storage-forbidden` became one bound report | A call of a type's own method gives nothing to an interface |
| 1304 | Ambiguity became `type-data-not-satisfied` | One `make` serves both interfaces, so the law is judged |
| 1316-unmentioned-bounded-owner-parameter, 1317, `test/0072` | `Make` is now `pub`; codes kept | A `pub` method's owner shows the interface that bounds it (1636) |
| 1428, 1495, 1530, 1639 | One report fewer each | Forced spelling, blanket member, `impl Self` and owner parameters of a constant no longer exist |

**Other kinds:** `fix/0009-refinement-path-fixes` replaces the hidden and forced paths with the fixes to receiver calls. `fix/1004`: the stale-spelling fix writes `@deprecated` on a method that a line relies on, which is then refused; the parser cannot see the line. `test/0004`, `0013`, `0014`, `0064`, `0068` (two), `0072` and `1056` have one method per name, and newtypes for built-in types. `api/0003` and `0009` lose a method on a library type. `test/0072-bounded-owner-parameter-mentioned` makes its interface `pub`, since `pub` methods show it. `parse/1099`, `1102`, `1114`, `1115` and `1119` pin recovery in an interface body or a top-level method.

**Coverage that went:** the `North`/`South` hidden label in 0032, and GN-25's "the bound wins over a blanket" in 0034. Neither can be written any more.

## Seen, not filed

- Spec: the section 6 example puts `impl` right after a `}`, against section 14's one blank line; line 1403 still says "the items of `R`'s own `impl`s".

- A call through an interface path with its labels out of order has a second, false `type-value-mismatch`, only beside the report on the path. `main` has it too.
- `Lo.rank(l)` on a refinement gets no safe fix, though section 5 promises one. `main` does the same.

## Review

- spec-reviewer (design, e490509b): fix-then-ship. 8 MAJOR and 3 MINOR, all taken into this note.
- spec-reviewer (review, 6ef118b9): fix-then-ship. 1 BLOCKER (a base's `mut self` method through a refinement's line), 1 MAJOR and 3 MINOR, fixed in e92a5ce6.
- rust-reviewer (review, 6ef118b9): fix-then-ship. No panic or hang found. 6 MAJOR and 2 MINOR: all fixed in e92a5ce6 but one, the stale-spelling fix, which `fix/1004` pins as accepted.
- spec-reviewer (review round 2, 9bfdfbc2): fix-then-ship. 1 MAJOR, a report on an `impl` line's private bound that the spec does not ask for: dropped, IL-18. 4,800 random bound queries agree with an independent solver.
