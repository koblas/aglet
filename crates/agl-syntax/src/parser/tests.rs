//! Parser unit tests: the depth limit, fuel, and the recogniser agreeing
//! with the type parser.

use super::region::MAX_DEPTH;
use crate::syntax_kind::SyntaxKind;
use crate::tree::{Child, WalkEvent};
use crate::{Parsed, parse_file, parse_stmts};

fn codes(p: &Parsed) -> Vec<&'static str> {
    p.diagnostics.iter().map(|d| d.code).collect()
}

/// Runs `f` on a thread with a 2 MB stack, as the note requires.
fn small_stack(f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap();
}

/// Each production nested `n` levels deep, as statements.
fn nests(n: usize) -> Vec<(&'static str, String)> {
    let r = |s: &str| s.repeat(n);
    vec![
        ("parens", format!("let x = {}1{}", r("("), r(")"))),
        ("lists", format!("let x = {}1{}", r("["), r("]"))),
        ("tuples", format!("let x = {}1{}", r("(1, "), r(")"))),
        ("calls", format!("let x = {}1{}", r("f("), r(")"))),
        ("ifs", format!("{}1{}", r("if a { "), r(" }"))),
        ("whiles", format!("{}{}", r("while a { "), r(" }"))),
        ("matches", format!("{}1{}", r("match a { _ => "), r(", }"))),
        ("lambdas", format!("let f = {}1{}", r("fn() { "), r(" }"))),
        ("text", format!("let t = {}x{}", r("\"{"), r("}\""))),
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
            assert_eq!(codes(&p), vec!["E0059"], "{name}");
        }
        let src = format!("module m\nfn f() {{ {} }}", "(".repeat(300));
        assert_eq!(codes(&parse_file(&src)), vec!["E0059"]);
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
    let item = "/// Doc.\npub fn f<T: Ord>(a: List<T>; by: Int) -> Option<T>\n  requires by > 0\n{\n  // c\n\n  let x = a.get(by)?\n  match x {\n    Some(v) => v,\n    None => { return None },\n  }\n}\n\n";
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
/// order. Runs over the lexer's cases (many invalid) and over truncations
/// of the parser's.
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
            &["E0050"],
        ),
        ("module m\nimpl Foo\nfn f() {}\ntest t {}\n", &["E0050"]),
        // Doc comments in skipped text add no E0060.
        (
            "module m\npub struct Foo {\n  /// The id.\n  id: Int,\n}\n",
            &["E0050"],
        ),
        (
            "module m\nclass Foo {\n  /// The id.\n  id: Int\n}\n",
            &["E0025"],
        ),
        // Statement keywords close an Insensitive region too.
        (
            "module m\nfn f(a: Int, b: Bool) {\n  g(a\n  assert b, \"x\"\n  h()\n}\n",
            &["E0051"],
        ),
        // A lone CR and an unclosed interpolation are the lexer's.
        ("let x = 1\rlet y = 2\n", &["E0001"]),
        ("let s = \"a {g({x\nlet y = 2\n", &["E0003"]),
        // Every arm missing its `,` is one E0053 with one edit each.
        (
            "module m\nfn f(x: Int) -> Int {\n  match x {\n    0 => 1\n    1 => 2\n    _ => 3\n  }\n}\n",
            &["E0053"],
        ),
    ];
    for (src, want) in cases {
        let p = if src.starts_with("module") {
            parse_file(src)
        } else {
            parse_stmts(src)
        };
        assert_eq!(codes(&p), want.to_vec(), "{src:?}");
    }
}
