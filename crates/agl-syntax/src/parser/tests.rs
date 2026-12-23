//! Parser unit tests: the depth limit, fuel, and the recogniser agreeing
//! with the type parser.

pub(crate) use super::region::MAX_DEPTH;
use crate::syntax_kind::SyntaxKind;
use crate::tree::{Child, WalkEvent};
use crate::{Parsed, parse_file, parse_interface, parse_items, parse_stmts};

fn codes(p: &Parsed) -> Vec<&'static str> {
    p.diagnostics.iter().map(|d| d.code).collect()
}

/// Runs `f` on a thread with a 2 MB stack, as the note requires.
pub(crate) fn small_stack(f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap();
}

/// Each production nested `n` levels deep, as statements.
pub(crate) fn nests(n: usize) -> Vec<(&'static str, String)> {
    let r = |s: &str| s.repeat(n);
    vec![
        ("parens", format!("let x = {}1{}", r("("), r(")"))),
        ("lists", format!("let x = {}1{}", r("["), r("]"))),
        ("tuples", format!("let x = {}1{}", r("(1, "), r(")"))),
        ("calls", format!("let x = {}1{}", r("f("), r(")"))),
        ("ifs", format!("{}1{}", r("if a { "), r(" }"))),
        ("if conditions", format!("{}a{}", r("if "), r(" { 1 }"))),
        ("whiles", format!("{}{}", r("while a { "), r(" }"))),
        ("matches", format!("{}1{}", r("match a { _ => "), r(", }"))),
        (
            "match scrutinees",
            format!("{}a{}", r("match "), r(" { _ => 1, }")),
        ),
        ("lambdas", format!("let f = {}1{}", r("fn() { "), r(" }"))),
        (
            "selects",
            format!("{}1{}", r("select { _ = c.recv(io) => "), r(", }")),
        ),
        ("types", format!("let x: {}Int{} = 1", r("List<"), r(">"))),
        (
            "tuple types",
            format!("let x: {}Int{} = 1", r("(Int, "), r(")")),
        ),
        ("fn types", format!("let x: {}Int = 1", r("fn() -> "))),
        (
            "ctor patterns",
            format!("let {}x{} = 1", r("Some("), r(")")),
        ),
        (
            "tuple patterns",
            format!("let {}x{} = 1", r("(a, "), r(")")),
        ),
        (
            "generic calls",
            format!("let x = f<{}Int{}>(1)", r("List<"), r(">")),
        ),
    ]
}

#[test]
fn nesting_to_the_limit_parses_on_a_small_stack() {
    small_stack(|| {
        for (name, src) in nests(MAX_DEPTH as usize - 1) {
            let p = parse_stmts(&src);
            assert_eq!(codes(&p), Vec::<&str>::new(), "{name}");
        }
    });
}

#[test]
fn nesting_past_the_limit_gives_one_e0059() {
    small_stack(|| {
        for (name, src) in nests(300) {
            let p = parse_stmts(&src);
            assert_eq!(codes(&p), vec!["syntax-nesting-excessive"], "{name}");
        }
        let src = format!("module m\nfn f() {{ {} }}", "(".repeat(300));
        assert_eq!(codes(&parse_file(&src)), vec!["syntax-nesting-excessive"]);
    });
}

#[test]
fn long_chains_do_not_nest() {
    small_stack(|| {
        let n = 5_000;
        let chains = [
            format!("let x = a{}", " + a".repeat(n)),
            format!("let x = f{}", "()".repeat(n)),
            format!("let x = a{}", ".b".repeat(n)),
            format!("if a {{ 1 }}{} else {{ 2 }}", " else if a { 1 }".repeat(n)),
        ];
        for src in chains {
            let p = parse_stmts(&src);
            assert_eq!(codes(&p), Vec::<&str>::new());
            // The tree and its dump are walked without recursion.
            let file = crate::SourceFile::new("t.agl", src.clone());
            assert!(!p.tree.to_json(&file, &p.tokens).is_empty());
        }
    });
}

#[test]
fn a_long_valid_file_never_runs_out_of_fuel() {
    let item = "/// Doc.\npub fn f<T: Ord>(a: List<T>; by: Int) -> Option<T>\n  requires by > 0\n{\n  // c\n\n  let x = a.get(by)?\n  return match x {\n    Some(v) => v,\n    None => { return None },\n  }\n}\n\n";
    let src = format!("module m\n\n{}", item.repeat(2_000));
    let p = parse_file(&src);
    assert_eq!(codes(&p), Vec::<&str>::new());
}

#[test]
fn a_run_of_comparisons_stays_linear() {
    // One E0052 for the whole chain; the time is what matters here.
    let src = format!("let x = a{}", " < B".repeat(20_000));
    let p = parse_stmts(&src);
    assert!(codes(&p).len() <= 1);
}

/// For every outermost type node in `p`: the recogniser, started at the
/// node's first token, ends just after its last token.
fn check_recogniser(name: &str, p: &Parsed) -> usize {
    let tree = &p.tree;
    let mut parents: Vec<u32> = Vec::new();
    let mut checked = 0;
    for ev in tree.preorder() {
        match ev {
            WalkEvent::Enter(n) => {
                let kind = tree.kind(n).unwrap();
                let parent = parents.last().and_then(|&q| tree.kind(q));
                let inner = parent == Some(SyntaxKind::UnionType)
                    || (parent == Some(SyntaxKind::FnType)
                        && tree.children(parents[parents.len() - 1]).last()
                            != Some(&Child::Node(n)));
                if kind == SyntaxKind::TypeArgs {
                    let first = first_token(tree, n);
                    let last = last_token(tree, n);
                    let mut r = super::Recogniser::default();
                    let end = r.type_args_end(&p.tokens, first as usize);
                    assert_eq!(end, Ok(last as usize + 1), "{name}: type args node {n}");
                    checked += 1;
                }
                if kind.is_type() && !inner {
                    let first = first_token(tree, n);
                    let last = last_token(tree, n);
                    let mut r = super::Recogniser::default();
                    let end = r.type_end(&p.tokens, first as usize);
                    assert_eq!(end, Some(last as usize + 1), "{name}: type node {n}");
                    checked += 1;
                }
                parents.push(n);
            }
            WalkEvent::Leave(_) => {
                parents.pop();
            }
            WalkEvent::Token(_) => {}
        }
    }
    checked
}

fn first_token(tree: &crate::Tree, n: u32) -> u32 {
    let mut n = n;
    loop {
        match tree.children(n).first().copied() {
            Some(Child::Token(t)) => return t,
            Some(Child::Node(c)) => n = c,
            None => panic!("empty node"),
        }
    }
}

fn last_token(tree: &crate::Tree, n: u32) -> u32 {
    let mut n = n;
    loop {
        match tree.children(n).last().copied() {
            Some(Child::Token(t)) => return t,
            Some(Child::Node(c)) => n = c,
            None => panic!("empty node"),
        }
    }
}

#[test]
fn recogniser_agrees_with_the_type_parser() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/parse");
    let mut cases = 0;
    let mut types = 0;
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with('0') {
            continue;
        }
        let src = std::fs::read_to_string(entry.path().join("input.agl")).unwrap();
        types += check_recogniser(&name, &parse_file(&src));
        cases += 1;
    }
    assert!(cases > 0 && types > 100, "{cases} cases, {types} types");
}

/// Any input, valid or not, gives a tree holding every token once, in
/// order. Runs over the lexer's cases (many invalid), over truncations of
/// the parser's, and over the parser's with one `}` deleted, the layouts
/// that body recovery (note 053) depends on.
#[test]
fn every_input_gives_a_lossless_tree() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance");
    let mut inputs = Vec::new();
    for kind in ["lex", "parse"] {
        for entry in std::fs::read_dir(root.join(kind)).unwrap().flatten() {
            if let Ok(src) = std::fs::read_to_string(entry.path().join("input.agl")) {
                inputs.push(src);
            }
        }
    }
    let mut all = Vec::new();
    for src in &inputs {
        all.push(src.clone());
        for cut in (0..src.len()).step_by(7) {
            if let Some(s) = src.get(..cut) {
                all.push(s.to_string());
            }
        }
        for (at, _) in src.match_indices('}') {
            let mut s = src.clone();
            s.remove(at);
            all.push(s);
        }
    }
    for src in all {
        for p in [
            parse_file(&src),
            parse_stmts(&src),
            crate::parse_items(&src),
        ] {
            let expected: Vec<u32> = (0..p.tokens.len() as u32 - 1).collect();
            assert_eq!(p.tree.token_indices(), expected, "{src:?}");
            // Recovery never hides an error: an `Error` node means some
            // diagnostic was reported.
            let has_error = p.tree.preorder().any(
                |ev| matches!(ev, WalkEvent::Enter(n) if p.tree.kind(n) == Some(SyntaxKind::Error)),
            );
            assert!(
                !has_error || !p.diagnostics.is_empty(),
                "Error node without a diagnostic: {src:?}"
            );
        }
    }
}

/// Inputs whose single root cause must give exactly these diagnostics.
#[test]
fn recovery_reports_one_cause() {
    let cases: &[(&str, &[&str])] = &[
        // A brace on its own line: the match has no body, and the block
        // after it is not read as one.
        (
            "module m\nfn f(x: Int) -> Int {\n  match x\n  {\n    0 => 1,\n    _ => 2,\n  }\n}\n",
            &["syntax-token-unexpected"],
        ),
        (
            "module m\nimpl Foo\nfn f() {}\n@budget(time: 1)\nbench \"t\" {}\n",
            &["syntax-impl-block-forbidden"],
        ),
        // An old block is one report, its `{` on the next line too.
        (
            "module m\nimpl Foo\n{\n  fn f() {}\n}\nfn g() {}\n",
            &["syntax-impl-block-forbidden"],
        ),
        // An error in a member stands beside the block's.
        (
            "module m\nimpl I for Foo {\n  fn f() { 1 + }\n}\nfn g() {}\n",
            &["syntax-impl-block-forbidden", "syntax-token-unexpected"],
        ),
        // A header that does not parse is the one report.
        (
            "module m\nimpl {\n  fn f() {}\n}\nfn g() {}\n",
            &["syntax-token-unexpected"],
        ),
        // An owner needs its `.`; a constant's takes no parameters.
        (
            "module m\nfn Foo<T>(x: T) {}\nfn g() {}\n",
            &["syntax-token-unexpected"],
        ),
        (
            "module m\nlet Foo<T>.zero: Int = 1\nfn g() {}\n",
            &["syntax-token-unexpected"],
        ),
        // A method ends an unclosed body as any function does.
        (
            "module m\nfn f() {\n  g(1)\n\nfn Foo.h(self) {}\n",
            &["syntax-delimiter-not-closed"],
        ),
        // Doc comments in skipped text add no E0060.
        (
            "module m\npub struct Foo {\n  /// The id.\n  id: Int,\n}\n",
            &["syntax-token-unexpected"],
        ),
        (
            "module m\nclass Foo {\n  /// The id.\n  id: Int\n}\n",
            &["foreign-class-inheritance"],
        ),
        // Statement keywords close an Insensitive region too.
        (
            "module m\nfn f(a: Int, b: Bool) {\n  g(a\n  assert b, \"x\"\n  h()\n}\n",
            &["syntax-delimiter-not-closed"],
        ),
        // A lone CR and an unclosed interpolation are the lexer's.
        ("let x = 1\rlet y = 2\n", &["lex-whitespace-forbidden"]),
        ("let s = f\"a {g(x\nlet y = 2\n", &["lex-string-not-closed"]),
        // A skipped token ends at its line: later statements are parsed.
        (
            "let x = 1 2\nlet y = 3 4\n",
            &["syntax-token-unexpected", "syntax-token-unexpected"],
        ),
        // A closed placeholder that holds more than one expression.
        (
            "let s = f\"{a b}\"\nlet y = 1\n",
            &["lex-placeholder-invalid"],
        ),
        (
            "let s = f\"{a +}\"\nlet y = 1 2\n",
            &["lex-placeholder-invalid", "syntax-token-unexpected"],
        ),
        // Each bad match arm is its own cause.
        (
            "module m\nfn f(x: Int) -> Int {\n  match x {\n    1.5 => 1,\n    2kg => 2,\n    (,) => 3,\n    _ => 4,\n  }\n}\n",
            &[
                "syntax-token-unexpected",
                "lex-number-suffix-invalid",
                "syntax-token-unexpected",
            ],
        ),
        // A missing `}`: the item keyword at column 1 ends the block, and
        // `g` parses as an item.
        (
            "module m\nfn f() {\n  let x = 1\n\nfn g() {\n  1\n}\n",
            &["syntax-delimiter-not-closed"],
        ),
        // A leading `|` without the `|x|` shape is not a lambda (E0035).
        (
            "module m\nfn f() {\n  a\n  |> b\n}\n",
            &["syntax-token-unexpected"],
        ),
        // Foreign symbols and bench names are plain strings.
        (
            "module m\nforeign fn g() -> Int = f\"x{y}\"\n",
            &["syntax-literal-not-plain"],
        ),
        (
            "module m\n@budget(time: 1)\nbench f\"a{b}\" {}\n",
            &["syntax-literal-not-plain"],
        ),
        ("module m\nfn t() {\n  assert x, f\"m{y}\"\n}\n", &[]),
        // Without a placeholder, E0006 alone covers an `f` there.
        (
            "module m\n@budget(time: 1)\nbench f\"a\" {}\n",
            &["lex-placeholder-missing"],
        ),
        // Braces in a plain literal are characters.
        ("module m\n@budget(time: 1)\nbench \"a{b}\" {}\n", &[]),
        // A test in another language's form is E0043, once per site.
        ("module m\ntest t {}\n", &["foreign-test-form"]),
        (
            "module m\nfn f() {\n  expect x == 1\n  expect(x)\n}\n",
            &["foreign-test-form"],
        ),
        // A placeholder left open inside an unclosed `(` on its line: the
        // lexer's E0005 is the cause.
        ("module m\nlet x: Int = f(f\"{a", &["lex-string-not-closed"]),
        // An unclosed block takes the rest of the file: no E0051.
        (
            "module m\nfn f() {\n  let s = \"\"\"\n    x",
            &["lex-block-not-closed"],
        ),
        // String operators from other languages.
        ("let s = \"a\" + b\n", &["foreign-string-plus"]),
        ("let s = a + \"b\" + c\n", &["foreign-string-plus"]),
        ("let s = \"%d\" % n\n", &["foreign-interpolation-syntax"]),
        (
            "let s = format!(\"{}\", x)\n",
            &["foreign-interpolation-syntax"],
        ),
        ("let s = f \"{x}\"\n", &["syntax-string-prefix-detached"]),
        // Every arm missing its `,` is one E0053 with one edit each.
        (
            "module m\nfn f(x: Int) -> Int {\n  match x {\n    0 => 1\n    1 => 2\n    _ => 3\n  }\n}\n",
            &["syntax-arm-comma-missing"],
        ),
        // The E0053 stands for the missing `}` only while nothing was
        // reported after it: an arm error between keeps the E0051.
        (
            "module m\nfn f(x: Int) -> Int {\n  let s = match x {\n    1 => 1\n    2 => )\n    3 => 3\n  let j = 3\n  j\n}\n",
            &[
                "syntax-delimiter-not-closed",
                "syntax-arm-comma-missing",
                "syntax-token-unexpected",
            ],
        ),
    ];
    let mut wrong = Vec::new();
    for (src, want) in cases {
        let p = if src.starts_with("module") {
            parse_file(src)
        } else {
            parse_stmts(src)
        };
        if codes(&p) != want.to_vec() {
            wrong.push(format!("{src:?}: {:?}, want {want:?}", codes(&p)));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Lists that section 2 requires to hold at least one element.
#[test]
fn empty_lists_are_rejected() {
    let cases = [
        "fn f<>() {}",
        "fn f(x: List<>) {}",
        "impl<> Foo {}",
        "type T = | A()",
        "fn f(x: Int) -> Int {\n  match x {\n    Foo() => 1,\n  }\n}",
        "fn f(;) {}",
        "fn f(a: Int;) {}",
        "type P = {}",
        "interface I {\n  law l() {}\n}",
    ];
    let wrong: Vec<String> = cases
        .iter()
        .map(|src| format!("module m\n{src}\n"))
        .filter(|src| codes(&parse_file(src)) != vec!["syntax-token-unexpected"])
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
    // A constructor pattern of `..` alone names no field before the rest.
    let rest = "module m\nfn f(x: Int) -> Int {\n  match x {\n    Foo(..) => 1,\n  }\n}\n";
    assert_eq!(codes(&parse_file(rest)), ["syntax-rest-pattern-misplaced"]);
}

/// The one diagnostic for `>=` after type arguments carries a safe fix that
/// splits it, and the parse goes on as if it were split.
#[test]
fn closing_angle_before_eq_is_split() {
    for src in ["let x: List<Int>= y\n", "let x: List<List<Int>>= y\n"] {
        let p = parse_stmts(src);
        assert_eq!(codes(&p), vec!["syntax-closing-angle-ambiguous"], "{src:?}");
        let fix = p.diagnostics[0].fixes.first().expect("a fix");
        assert_eq!(fix.applicability, crate::diag::Applicability::Safe);
        assert_eq!(fix.edits[0].replace, " ");
    }
}

/// E0053's fix applies only when every arm without its `,` is followed by
/// the closer or another arm, so applying it cannot leave a new E0050 or
/// the E0053 itself.
#[test]
fn missing_comma_fix_only_before_an_arm() {
    let src = "module m\nfn f(x: Int) -> Int {\n  match x {\n    0 => 1\n    let y = 2\n  }\n}\n";
    let p = parse_file(src);
    assert_eq!(
        codes(&p),
        vec!["syntax-arm-comma-missing", "syntax-token-unexpected"]
    );
    assert!(p.diagnostics[0].fixes.is_empty());
    let src = "module m\nfn f(x: Int) -> Int {\n  match x {\n    0 => 1\n    let y = 2\n    _ => 3\n  }\n}\n";
    let p = parse_file(src);
    assert_eq!(
        codes(&p),
        vec!["syntax-arm-comma-missing", "syntax-token-unexpected"]
    );
    assert!(p.diagnostics[0].fixes.is_empty());
}

/// Unwinding many unclosed regions at the end of input costs no fuel: each
/// reports its E0051.
#[test]
fn unwinding_many_regions_keeps_fuel() {
    let src = format!("let x = {}", "[".repeat(250));
    let p = parse_stmts(&src);
    assert!(
        codes(&p)
            .iter()
            .all(|&c| c == "syntax-delimiter-not-closed"),
        "{:?}",
        p.diagnostics.last()
    );
    assert_eq!(codes(&p).len(), 250);
}

/// Each message below has an input that reaches it, alone. (Messages that
/// a conformance case already pins are not repeated here.)
#[test]
fn every_message_is_reachable() {
    let cases: &[(&str, &str)] = &[
        (
            "module m\nfn f(x: Int) -> Int {\n  match x {\n    0 => 1 2,\n  }\n}\n",
            "expected `,` after the match arm",
        ),
        (
            "module m\ntype X = Int in 5\n",
            "expected `..<`, `..=` or `..`",
        ),
        ("module m\nfn f() 5 {}\n", "expected `{`"),
        ("let x = a.(b)\n", "expected a field or method name"),
        (
            "module m\nfn f(a: Int; b: Int; c: Int) {}\n",
            "expected a parameter (a parameter list has one `;` at most)",
        ),
        (
            "module m\ntype X = 5\n",
            "expected a record, a sum, `new` or a refinement",
        ),
        (
            "module m\nforeign fn f() = 5\n",
            "expected a string literal",
        ),
        ("let x: 5 = 1\n", "expected a type"),
        ("let x: a.b = 1\n", "expected a type name"),
        ("module m\n5\n", "expected an item"),
        (
            "module m\nfn f() {}\nimport x\n",
            "expected an item (imports come before the items of a file)",
        ),
        (
            "module m\nfn f(x: String) -> Int {\n  match x {\n    f\"a{x}\" => 1,\n  }\n}\n",
            "a literal pattern must be a plain string literal",
        ),
        (
            "let (a) = 1\n",
            "a tuple pattern has two or more elements; write the pattern without parentheses",
        ),
    ];
    let mut wrong = Vec::new();
    for (src, msg) in cases {
        let p = if src.starts_with("module") {
            parse_file(src)
        } else {
            parse_stmts(src)
        };
        let msgs: Vec<&str> = p.diagnostics.iter().map(|d| d.message.as_str()).collect();
        if msgs.len() != 1 || !msgs[0].starts_with(msg) {
            wrong.push(format!("{src:?}: {msgs:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A resource type in an interface file may list `requires` and have no
/// definition (DOC-SPEC 13); in a source file the `=` is required.
#[test]
fn interface_resource_requires() {
    let src = "module std.stream\n\npub resource type Writer<K: Sink> requires finish\npub opaque resource type Tx requires commit | rollback\n";
    let p = parse_interface(src);
    assert!(p.diagnostics.is_empty(), "{:?}", codes(&p));
    let requires = p
        .tree
        .preorder()
        .filter(
            |e| matches!(e, WalkEvent::Enter(n) if p.tree.kind(*n) == Some(SyntaxKind::Requires)),
        )
        .count();
    assert_eq!(requires, 2);
    let f = parse_file("module m\n\npub resource type Writer requires finish\n");
    assert_eq!(codes(&f), ["syntax-token-unexpected"]);
}

/// An interface file: bodiless functions and `Owner.name(…)` lines parse
/// clean (design 027).
#[test]
fn interface_file_items() {
    let src = "module std.x\n\nfn List<T: Ord>.sort(self) -> List<T>\nfn List<T>.map<U>(self, f: fn(T) -> U) -> List<U>\nList<T>.from(items: List<T>) -> List<T>\nSeq.unfold<S>(start: S, step: fn(S) -> Option<(T, S)>) -> Seq<T>\nSeq.range(; from: Int, to: Int) -> Seq<Int>\npub fn join(parts: List<String>; separator: String) -> String\npub let pi: Float\npub let e: Float = 2.7\n";
    let p = parse_interface(src);
    assert!(p.diagnostics.is_empty(), "{:?}", codes(&p));
    let kinds: Vec<SyntaxKind> = p
        .tree
        .preorder()
        .filter_map(|e| match e {
            WalkEvent::Enter(n) => p.tree.kind(n),
            _ => None,
        })
        .filter(|k| {
            matches!(
                k,
                SyntaxKind::ImplDecl
                    | SyntaxKind::FnDecl
                    | SyntaxKind::AssocSig
                    | SyntaxKind::ConstDecl
            )
        })
        .collect();
    use SyntaxKind::{AssocSig, ConstDecl, FnDecl};
    assert_eq!(
        kinds,
        [
            FnDecl, FnDecl, AssocSig, AssocSig, AssocSig, FnDecl, ConstDecl, ConstDecl
        ]
    );
}

/// An interface file may declare a type with no body, as `agl api` writes
/// an opaque one; a source file may not.
#[test]
fn interface_type_without_body() {
    let src = "module std.x\n\npub opaque type Secret\npub resource type File\npub opaque type Cell<T>\npub type Port = Int in 0..=9\n";
    let p = parse_interface(src);
    assert!(p.diagnostics.is_empty(), "{:?}", codes(&p));
    let decls = p
        .tree
        .preorder()
        .filter(
            |e| matches!(e, WalkEvent::Enter(n) if p.tree.kind(*n) == Some(SyntaxKind::TypeDecl)),
        )
        .count();
    assert_eq!(decls, 4);
    let p = parse_file("module a\n\npub opaque type Secret\n");
    assert!(!p.diagnostics.is_empty());
    // A plain type needs its body even in an interface file.
    let p = parse_interface("module std.x\n\npub type Bare\n");
    assert!(!p.diagnostics.is_empty());
}

/// A source file keeps E0050 on a bodiless `fn`, and has no `Owner.name`
/// item.
#[test]
fn source_file_needs_bodies() {
    let p = parse_file("module a\n\nfn f(x: Int) -> Int\n");
    assert_eq!(codes(&p), ["syntax-token-unexpected"]);
    let p = parse_file("module a\n\nInt.parse(text: String) -> Option<Int>\n");
    assert_eq!(codes(&p), ["syntax-token-unexpected"]);
    // A constant needs its initializer outside an interface file.
    let p = parse_file("module a\n\nlet pi: Float\n");
    assert_eq!(codes(&p), ["syntax-token-unexpected"]);
}

/// Malformed interface lines recover: each gives a diagnostic and the
/// parse returns (design 027).
#[test]
fn interface_file_recovers() {
    for src in [
        "Int parse(text: String) -> Int\n",
        "Int.(text: String)\n",
        "fn (self) -> Int\n",
        "impl Int {\n  fn abs(self) -> Int\n",
        "fn f() -> Int\nmodule m\n",
        "Int.parse(text: String\nfn g()\n",
        "impl<T List<T>\nfn len(self) -> Int\n",
    ] {
        small_stack(move || {
            let p = parse_interface(src);
            assert!(!p.diagnostics.is_empty(), "{src:?}");
        });
    }
    small_stack(|| {
        let p = parse_interface("impl Int {\n  fn abs(self) -> Int\n}\n");
        assert_eq!(codes(&p), ["syntax-impl-block-forbidden"]);
    });
}

/// The kinds of the items of a clean parse of `src`, each with the text of
/// its `Owner`.
fn owned_items(p: &Parsed, src: &str) -> Vec<(SyntaxKind, String)> {
    assert!(p.diagnostics.is_empty(), "{:?}", codes(p));
    let nodes = |n: u32| {
        (p.tree.children(n).iter()).filter_map(|c| match c {
            crate::tree::Child::Node(m) => Some(*m),
            crate::tree::Child::Token(_) => None,
        })
    };
    nodes(p.tree.root().expect("a root"))
        .filter_map(|n| {
            let owner = nodes(n)
                .find(|&m| p.tree.kind(m) == Some(SyntaxKind::Owner))
                .map(|m| p.tree.node(m).expect("a node").span.range())
                .map_or("", |r| src.get(r).expect("in range"));
            Some((p.tree.kind(n)?, owner.to_string()))
        })
        .collect()
}

/// Items that name their type (DOC-SPEC 2 `Owner`, 5): the type's
/// parameters are the owner's, and a qualified owner is kept to report.
#[test]
fn owners_of_items() {
    use SyntaxKind::{ConstDecl, FnDecl, ImplDecl};
    let src = "fn Pair<T: Show + Conv<fn(Int) -> Int>, U>.show<V>(self) -> String { \"\" }\npub let Money.zero: Money = Money(0)\nfn other.Order.total(self) -> Int { 1 }\nimpl<T: Show> Show for Pair<T, Int>\nfn free() {}\n";
    let p = parse_items(src);
    let want = [
        (FnDecl, "Pair<T: Show + Conv<fn(Int) -> Int>, U>"),
        (ConstDecl, "Money"),
        (FnDecl, "other.Order"),
        (ImplDecl, ""),
        (FnDecl, ""),
    ];
    assert_eq!(
        owned_items(&p, src),
        want.map(|(k, o)| (k, o.to_string())).to_vec()
    );
}

/// An owner and its `.` may be on different lines, with a comment between.
#[test]
fn an_owner_may_end_its_line() {
    let src = "fn Money\n  .half(self) -> Int { 1 }\nfn Pair<\n  T, // c\n> // d\n  .show(self) {}\nlet Money\n  .zero: Int = 1\nfn other\n  .Order // e\n  .total(self) {}\n";
    let p = parse_items(src);
    let owners: Vec<String> = owned_items(&p, src).into_iter().map(|i| i.1).collect();
    assert_eq!(
        owners,
        ["Money", "Pair<\n  T, // c\n>", "Money", "other\n  .Order"]
    );
}

/// The members of a type in an interface file, each naming its owner
/// (DOC-SPEC 3, 13).
#[test]
fn interface_file_owners() {
    use SyntaxKind::{AssocSig, ConstDecl, FnDecl, ImplDecl};
    let src = "fn Pair<T: Show>.show(self) -> String\nPair<T>.of(left: T, right: T) -> Pair<T>\nPair.arity: Int\nimpl<T: Show> Show for Pair<T>\nfn percent(self) -> Int\nMoney.usd(n: Int) -> Money\nMoney.zero: Money\n";
    let p = parse_interface(src);
    let want = [
        (FnDecl, "Pair<T: Show>"),
        (AssocSig, "Pair<T>"),
        (ConstDecl, "Pair"),
        (ImplDecl, ""),
        (FnDecl, ""),
        (AssocSig, "Money"),
        (ConstDecl, "Money"),
    ];
    assert_eq!(
        owned_items(&p, src),
        want.map(|(k, o)| (k, o.to_string())).to_vec()
    );
}

/// The fuel message (P-19) has no input that reaches it: a parser that
/// runs out of fuel reports it once, at the token where it stuck (D2, #33).
#[test]
fn out_of_fuel_reports_the_internal_message() {
    use super::cursor::FUEL;
    use super::{Entry, Parser};
    let src = "a";
    let lexed = crate::lexer::lex(src);
    let p = Parser::new(src, &lexed.tokens, Vec::new(), false);
    for _ in 0..=FUEL {
        p.current();
    }
    let (_, diags) = p.parse(Entry::Stmts);
    let got: Vec<(&str, &str)> = diags.iter().map(|d| (d.code, d.message.as_str())).collect();
    assert_eq!(
        got,
        [(
            "syntax-parser-stalled",
            "internal: the parser made no progress here; input after this point was not parsed"
        )]
    );
}

/// The lines (1-based) of the `{` tokens `unmatched_braces` marks in `src`.
fn marked_lines(src: &str) -> Vec<usize> {
    let tokens = crate::lexer::lex(src).tokens;
    super::unmatched_braces(&tokens, &super::lines(src))
        .open
        .into_iter()
        .map(|i| {
            src.as_bytes()[..tokens[i].span.start as usize]
                .iter()
                .filter(|&&b| b == b'\n')
                .count()
                + 1
        })
        .collect()
}

#[test]
fn the_nested_body_missing_its_brace_is_marked() {
    // A match missing its `}` inside a function: the match, not the function.
    let a = "fn f() {\n  let k = match x {\n    _ => 1,\n\n  k\n}\n";
    assert_eq!(marked_lines(a), [2]);
    // A method missing its `}` before an indented member: the method.
    let b = "impl P {\n  fn a() {\n    1\n\n  fn b() {\n    2\n  }\n}\n";
    assert_eq!(marked_lines(b), [2]);
    // At the end of input every body left open is marked, as before.
    assert_eq!(marked_lines("fn f() {\n  if c {\n"), [1, 2]);
}

#[test]
fn a_balanced_file_marks_nothing_whatever_its_indentation() {
    let src = "fn f() {\n    if c {\n  }\n      }\n";
    assert!(marked_lines(src).is_empty());
}

#[test]
fn the_indentation_pass_falls_back_to_the_plain_pass() {
    // Brace lines indented with tabs and with spaces: the plain pass's
    // outermost brace.
    let mixed = "fn f() {\n\tlet k = match x {\n\t\t_ => 1,\n\n  k\n  }\n";
    assert_eq!(marked_lines(mixed), [1]);
    // A `}` mid-line pairs with the top, as the plain pass does.
    let mid = "fn f() {\n  let k = match x {\n    _ => 1,\n\n  k }\n";
    assert_eq!(marked_lines(mid), [1]);
    // A line after a re-paired `}` indented in the other style, no deeper.
    let other = "fn f() {\n\tif a {\n\t\tif b {\n\t\t\tx\n\t}\n y\n}\n";
    assert_eq!(marked_lines(other), [1]);
    // Without it, the same nest marks the innermost body.
    let same = "fn f() {\n\tif a {\n\t\tif b {\n\t\t\tx\n\t}\n\ty\n}\n";
    assert_eq!(marked_lines(same), [3]);
}

#[test]
fn tab_indentation_is_compared_as_written() {
    let tab = "fn f() {\n\tlet k = match x {\n\t\t_ => 1,\n\n\tk\n}\n";
    assert_eq!(marked_lines(tab), [2]);
}

#[test]
fn a_balanced_prefix_is_not_read_for_indentation() {
    // `fn a`'s misindented `}` would pair `fn a`'s `{` and leave a `}` over.
    let src = "fn a() {\n  if c {\n    1\n}\n  2\n}\n\nfn b() {\n  let k = match x {\n    _ => 1,\n\n  k\n}\n";
    assert_eq!(marked_lines(src), [9]);
}

#[test]
fn a_chain_of_repairings_marks_the_innermost_body() {
    let src = "fn f() {\n  if c {\n    let k = g(fn(x) {\n      x\n  }\n  0\n}\n";
    assert_eq!(marked_lines(src), [3]);
    // Only the `}` that skipped open entries is re-paired for the parser.
    let tokens = crate::lexer::lex(src).tokens;
    let found = super::unmatched_braces(&tokens, &super::lines(src));
    assert_eq!(found.repaired.len(), 1);
    // The chain's last `}` pairs the top of the stack left of its `{`.
    let refused = "fn f() {\n  if c {\n    let k = g(fn(x) {\n      x\n  })\n  }\n  0\n";
    assert_eq!(marked_lines(refused), [1]);
    // A mid-line `}` ending the chain is not held to its `{`'s width.
    let mid = "fn f() {\n  let k = g(fn(x) {\n    h(fn(y) {\n      y\n  })\n  let j = 3\n  j}\n";
    assert_eq!(marked_lines(mid), [3]);
}

#[test]
fn a_balanced_tail_is_read_only_from_an_item_keyword() {
    // The match missing its `}` sits in `fn a`; the items after it are
    // balanced, each with a misindented `}`.
    let head = "fn a() {\n  let k = match x {\n    _ => 1,\n\n  k\n}\n\n";
    let tail = "  if c {\n    1\n}\n  2\n}\n";
    for item in ["fn b() {\n", "pub fn b() {\n", "impl P {\n"] {
        let src = format!("{head}{item}{tail}");
        assert_eq!(marked_lines(&src), [2], "{item}");
    }
    // A lambda, a statement or a comment at column 1 inside `fn a` is not a
    // tail start: the match is still found.
    for line in ["fn(y) { y }\n", "let y = 1\n", "return 0\n", "// old\n"] {
        let src = format!("fn a() {{\n{line}  let k = match x {{\n    _ => 1,\n\n  k\n}}\n");
        assert_eq!(marked_lines(&src), [3], "{line}");
    }
    // No balanced tail at all: the whole file is read, as before.
    assert_eq!(marked_lines("fn f() {\n  if c {\n"), [1, 2]);
    // A tab-indented balanced tail after a space-indented unclosed body is
    // not read, so it forces no mixed-indentation fallback.
    let tabs = format!("{head}fn b() {{\n\tif c {{\n\t\t1\n}}\n\t2\n}}\n");
    assert_eq!(marked_lines(&tabs), [2]);
}

#[test]
fn a_balanced_item_between_unclosed_ones_is_not_read() {
    // Two items each missing a match's `}`, with a balanced item between
    // them whose `}` is misindented (note 404).
    let open =
        |name: &str| format!("fn {name}() {{\n  let k = match x {{\n    _ => 1,\n  k\n}}\n\n");
    let mid = "fn b() {\n  if c {\n    1\n}\n  2\n}\n\n";
    let src = format!("{}{mid}{}", open("a"), open("c"));
    assert_eq!(marked_lines(&src), [2, 15]);
    // Several balanced items between them, one with a tab-indented body:
    // none is read, so none forces a fallback.
    let tabs = "fn t() {\n\tif c {\n\t\t1\n}\n\t2\n}\n\n";
    let src = format!("{}{mid}{tabs}{}", open("a"), open("c"));
    assert_eq!(marked_lines(&src), [2, 22]);
    // An item with a `}` too many is not balanced: it is still read, and
    // the plain result stands, as before.
    let extra = "fn b() {\n  1\n}\n}\n\n";
    let src = format!("{}{extra}{}", open("a"), open("c"));
    assert_eq!(marked_lines(&src), [13]);
}

/// A file whose one function has a doc comment of `n` lines.
fn documented(n: usize) -> String {
    format!(
        "module m\n\n{}pub fn f() -> Int {{ 1 }}\n",
        "/// t.check(true)\n".repeat(n)
    )
}

/// The cursor's resolve steps for parsing `src`.
fn resolve_steps(src: &str) -> u64 {
    use super::cursor::RESOLVE_STEPS;
    let before = RESOLVE_STEPS.with(std::cell::Cell::get);
    let p = parse_file(src);
    assert!(p.diagnostics.is_empty(), "{:?}", codes(&p));
    RESOLVE_STEPS.with(std::cell::Cell::get) - before
}

#[test]
fn a_long_doc_comment_parses_in_linear_steps() {
    let (n, twice) = (
        resolve_steps(&documented(2_000)),
        resolve_steps(&documented(4_000)),
    );
    assert!(
        twice * 10 <= n * 22,
        "{n} steps for 2000 doc lines, {twice} for 4000"
    );
}

#[test]
fn children_past_lead_of_a_documented_function_has_the_same_length_for_any_doc_comment() {
    let past = |n: usize| {
        let p = parse_file(&documented(n));
        let f = p.tree.preorder().find_map(|e| match e {
            WalkEvent::Enter(m) if p.tree.kind(m) == Some(SyntaxKind::FnDecl) => Some(m),
            _ => None,
        });
        let f = f.expect("a FnDecl");
        assert_eq!(
            p.tree.children(f).len() - p.tree.children_past_lead(f).len(),
            2 * n
        );
        p.tree.children_past_lead(f).len()
    };
    assert_eq!(past(10), past(1_000));
}
