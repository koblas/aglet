//! The rewrite of old blocks, on text: each input is checked as a package,
//! the fixes of the old blocks alone are applied, once, and the result is
//! compared.

use super::CODE;
use crate::{FileReport, PackageSource, check_package};
use agl_syntax::diag::{Edit, apply_fixes};
use agl_syntax::parse_file;

const MANIFEST: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2027\"\n";

fn check(files: &[(&str, &str)]) -> Vec<FileReport> {
    let report = check_package(PackageSource {
        manifest: MANIFEST.as_bytes().to_vec(),
        files: (files.iter())
            .map(|(n, t)| ((*n).to_string(), t.as_bytes().to_vec()))
            .collect(),
    });
    assert!(report.internal.is_empty(), "{:?}", report.internal);
    report.files.into_iter().skip(1).collect()
}

/// `f` after one pass over its old blocks.
fn once(f: &FileReport) -> String {
    let fixes: Vec<&[Edit]> = f
        .diagnostics
        .iter()
        .filter(|d| d.code == CODE)
        .filter_map(|d| d.fixes.first().map(|x| x.edits.as_slice()))
        .collect();
    for fix in &fixes {
        let mut spans: Vec<_> = fix.iter().map(|e| e.span).collect();
        spans.sort_unstable();
        assert!(
            spans.windows(2).all(|w| w[0].end <= w[1].start),
            "edits overlap: {spans:?}"
        );
    }
    apply_fixes(f.file.text(), &fixes)
}

/// Asserts that `body`, after the `module` line of a file on its own,
/// becomes `want`, which checks with no report.
#[track_caller]
fn becomes(body: &str, want: &str) {
    becomes_with(body, want, &[]);
}

/// [`becomes`], where `want` has reports of `codes`: mistakes the old
/// blocks hid.
#[track_caller]
fn becomes_with(body: &str, want: &str, codes: &[&str]) {
    let files = check(&[("src/main.agl", &format!("module app\n\n{body}"))]);
    let got = once(&files[0]);
    assert_eq!(got, format!("module app\n\n{want}"));
    let after = check(&[("src/main.agl", &got)]);
    let found: Vec<_> = after[0].diagnostics.iter().map(|d| d.code).collect();
    assert_eq!(found, codes, "{got}");
}

/// Why each old block of `files` is left, by its line; a block with a fix
/// is not listed.
fn left(files: &[(&str, &str)]) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for f in check(files) {
        for d in f.diagnostics.iter().filter(|d| d.code == CODE) {
            let why = d.message.split_once("leaves this block: ").map(|x| x.1);
            assert_eq!(why.is_none(), !d.fixes.is_empty(), "{}", d.message);
            if let Some(why) = why {
                out.push((f.file.line_col(d.span.start).line as usize, why.to_string()));
            }
        }
    }
    out
}

/// Asserts that the one old block of `body` that is left is left for `why`.
#[track_caller]
fn left_for(body: &str, why: &str) {
    let reasons: Vec<String> = left(&[("src/main.agl", &format!("module app\n\n{body}"))])
        .into_iter()
        .map(|r| r.1)
        .collect();
    assert_eq!(reasons, [why]);
}

/// The files of conformance case `name`, by path.
fn case(name: &str) -> Vec<(String, String)> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../conformance/fix")
        .join(name);
    ["src/main.agl", "src/shapes/shapes.agl"]
        .iter()
        .map(|p| {
            let text = std::fs::read_to_string(root.join(p)).expect("a case file");
            ((*p).to_string(), text)
        })
        .collect()
}

fn borrowed(files: &[(String, String)]) -> Vec<(&str, &str)> {
    files
        .iter()
        .map(|(n, t)| (n.as_str(), t.as_str()))
        .collect()
}

#[test]
fn every_block_of_a_file_goes_in_one_pass() {
    let files = case("0029-impl-blocks");
    assert_eq!(left(&borrowed(&files)), []);
    let main = &check(&borrowed(&files))[0];
    let got = once(main);
    assert!(parse_file(&got).diagnostics.is_empty(), "{got}");
    let want = "// What a version can do.
// the basics

/// The first version.
pub let Version.first: Version = Version(major: 1, minor: 0)

// Kept with `next`.
@noalloc
pub fn Version.next(self) -> Version {
  // Inside the body.
  Version(major: self.major + 1, minor: 0)
}

@deprecated(\"use `next`\")
pub fn Version.bump(self) -> Version { self.next() }

pub fn Version.make(major: Int) -> Self { Version(major: major, minor: 0) }

fn Version.note(self) -> String {
  let text = \"\"\"
      first
        second\"\"\"
  return text
}
// The last word.

// By major, then minor.
pub fn Version.cmp(self, other: Version) -> Ordering {
  match self.major.cmp(other.major) {
    Equal => self.minor.cmp(other.minor),
    o => o,
  }
}

impl Ord for Version // after

// A private interface leaves the method private.
fn Version.secret(self) -> Int { self.minor }

impl Hidden for Version

pub fn Version.area(self) -> Int { self.major * self.minor }

pub fn Version.sides(self) -> Int { 4 }

impl shapes.Shape for Version

type Pair<A, B> = { left: A, right: B }

fn Pair<X, Y>.swap(self) -> Pair<Y, X> { Pair(left: self.right, right: self.left) }

fn Pair<X, Y>.with<Z>(self, z: Z) -> (X, Z) { (self.left, z) }

// The type is private, so `name` stays private.
fn Pair<A: Named, B: Named + Show>.name(self) -> String { f\"{self.left.name()} {self.right}\" }

impl<A: Named, B: Named + Show> Named for Pair<A, B>

pub type Crate<T> = { item: T }

// `Named` is private, and so is `peek`: nothing shows it.
fn Crate<T: Named>.peek(self) -> String { self.item.name() }

interface Marker {}

impl Marker for Version

// Kept from an empty block.

fn main() -> Int { Version.first.next().secret() }
";
    let (_, tail) = got
        .split_once("minor: Int }\n\n")
        .expect("the type of the case");
    assert_eq!(tail, want);
}

#[test]
fn a_block_that_cannot_go_says_why() {
    let files = case("1014-impl-block-refused");
    let one = "and a type has one item of each name";
    let wrap = |t: &str| {
        format!(
            "`{t}` is not a type of this module, so it takes no method here: wrap it in a \
             newtype, `type Name = new {t}`"
        )
    };
    let not_every = |t: &str| {
        format!(
            "`{t}` is not the type for every argument: a method is on the type with its \
             parameters, each one different"
        )
    };
    let want = [
        (
            16,
            format!("`name` is also in `impl Coded for Money`, {one}"),
        ),
        (
            20,
            format!("`name` is also in `impl Named for Money`, {one}"),
        ),
        (30, wrap("Int")),
        (34, wrap("(Int, Int)")),
        (38, wrap("shapes.Square")),
        (
            42,
            "`T` is a type parameter, and a method belongs to one type: put it on a newtype, \
             `type Name<T> = new T`"
                .to_string(),
        ),
        (49, not_every("Pack<Int>")),
        (55, not_every("Duo<T, T>")),
        (
            62,
            "`clamp` is also a method of `Int`, a base of `Level`".to_string(),
        ),
        (69, "`Named` declares no function `bark`".to_string()),
        (
            78,
            "`Pct.of` is built in, as for every refinement".to_string(),
        ),
        (
            85,
            "the constant `empty` uses `Self`, and the type of a constant is named with no \
             parameters"
                .to_string(),
        ),
        (
            96,
            "`conv` has to be `pub`, as its interface and its type are, and `Money` in its \
             signature is private"
                .to_string(),
        ),
        (
            103,
            "`size` is `pub`, and its signature would show `Coded`, which is private: make \
             `Coded` `pub`, or `size` private"
                .to_string(),
        ),
        (
            108,
            "`Coded` is an interface, and a method belongs to a type".to_string(),
        ),
    ];
    assert_eq!(left(&borrowed(&files)), want);
    // The block on its own goes, though the others stay.
    let got = once(&check(&borrowed(&files))[0]);
    assert!(
        got.contains(
            "// This one is on its own.\nfn Money.half(self) -> Int { self.cents / 2 }\n\n//"
        ),
        "{got}"
    );
}

#[test]
fn blocks_on_one_line() {
    becomes(
        "type A = { n: Int }\n\nimpl A { fn f(self) -> Int { 1 } }\n\ninterface I {\n  fn g(self) -> Int\n}\n\nimpl I for A { fn g(self) -> Int { 1 } }\n",
        "type A = { n: Int }\n\nfn A.f(self) -> Int { 1 }\n\ninterface I {\n  fn g(self) -> Int\n}\n\nfn A.g(self) -> Int { 1 }\n\nimpl I for A\n",
    );
}

#[test]
fn an_empty_block_goes_and_keeps_its_comments() {
    becomes(
        "type A = Int in 0..\n\nimpl A {}\n\nimpl A {\n}\n\n/// Doc.\nimpl A {} // why\n\nimpl A // here\n{}\n\nfn f() {}\n",
        "type A = Int in 0..\n\n// Doc.\n// why\n\n// here\n\nfn f() {}\n",
    );
    becomes(
        "type A = { n: Int }\n\nimpl A {}\n",
        "type A = { n: Int }\n",
    );
}

/// The owner's parameters are in the type's order, with the block's bounds.
#[test]
fn the_owner_lists_the_parameters_as_the_type_does() {
    becomes_with(
        "type P<A, B> = { a: A, b: B }\n\nimpl<A: Show + Ord, B> P<B, (A)> {\n  fn f(self) -> A { self.b }\n\n  let one: Int = 1\n}\n",
        "type P<A, B> = { a: A, b: B }\n\nfn P<B, A: Show + Ord>.f(self) -> A { self.b }\n\nlet P.one: Int = 1\n",
        &["format-file-not-canonical"],
    );
}

/// The lines of a block string keep their place, those of a placeholder and
/// of a string inside it too.
#[test]
fn the_text_of_a_string_does_not_move() {
    becomes(
        "type A = { n: Int }\n\nimpl A {\n  fn f(self) -> String {\n    let a = f\"\"\"\n      n {self.n} m\n        k\"\"\"\n    // c\n    return a\n  }\n}\n",
        "type A = { n: Int }\n\nfn A.f(self) -> String {\n  let a = f\"\"\"\n      n {self.n} m\n        k\"\"\"\n  // c\n  return a\n}\n",
    );
}

/// A function that already has `pub` keeps the one, and the doc comment of
/// a block goes to its first member.
#[test]
fn pub_is_written_once() {
    becomes(
        "pub type A = { n: Int }\n\n/// Doc.\nimpl Show for A {\n  /// More.\n  pub fn show(self) -> String { \"\" }\n}\n",
        "pub type A = { n: Int }\n\n/// Doc.\n/// More.\npub fn A.show(self) -> String { \"\" }\n\nimpl Show for A\n",
    );
}

/// A name is looked for in every file of the module, in items that name
/// their type already, and along a refinement chain, both ways.
#[test]
fn a_name_is_looked_for_in_the_whole_program() {
    let files = [
        (
            "src/a.agl",
            "module app\n\ntype A = { n: Int }\n\nimpl A {\n  fn f(self) -> Int { 1 }\n}\n",
        ),
        (
            "src/b_test.agl",
            "module app\n\nimpl A {\n  fn f(self) -> Int { 2 }\n}\n\nfn A.g(self) -> Int { 1 }\n\nimpl A {\n  let g: Int = 1\n}\n",
        ),
        (
            "src/c.agl",
            "module app\n\ntype B = Natural in 0..<9\n\ntype C = B in 0..<5\n\nimpl B {\n  fn h(self) -> Int { 1 }\n\n  fn make() -> Int { 1 }\n}\n\nimpl C {\n  fn h(self) -> Int { 1 }\n}\n\nimpl C {\n  fn make() -> Int { 1 }\n}\n\nimpl Show for C {\n  fn show(self) -> String { \"\" }\n}\n",
        ),
    ];
    let one = "and a type has one item of each name";
    let want = [
        (
            5,
            format!("`f` is also in another `impl A` of `src/b_test.agl`, {one}"),
        ),
        (
            3,
            format!("`f` is also in another `impl A` of `src/a.agl`, {one}"),
        ),
        (9, format!("`g` is also in `A.g`, {one}")),
        (
            7,
            "`h` is also a method of `C`, a refinement of `B`, in `impl C`".to_string(),
        ),
        (
            13,
            "`h` is also a method of `B`, a base of `C`, in `impl B`".to_string(),
        ),
        (
            21,
            "`show` is also a method of `Int`, a base of `C`".to_string(),
        ),
    ];
    assert_eq!(left(&files), want);
}

#[test]
fn more_reasons() {
    left_for(
        "type A = { n: Int }\n\nimpl Data for A {}\n",
        "the compiler implements `Data` for every type that can have it, so the block goes",
    );
    left_for(
        "type A = { n: Int }\n\ninterface I<T> {\n  fn f(self) -> T\n}\n\nimpl<T> I<T> for A {\n  fn f(self) -> T { todo }\n}\n",
        "`A` does not use the parameter `T`, which a method could then not name",
    );
    left_for(
        "type A = { n: Int }\n\ninterface I {\n  fn f(self) -> Int\n\n  law l(a: Self) {\n    a.f() == 1\n  }\n}\n\nimpl I for A {\n  fn f(self) -> Int { 1 }\n\n  fn l(a: A) -> Bool { true }\n}\n",
        "`l` is a law of `I`, which no type writes",
    );
    left_for(
        "type A = { n: Int }\n\nimpl A {\n  fn f(self) -> Int { 1 }\n\n  fn f(self) -> Int { 1 }\n}\n",
        "`f` is in it twice, and a type has one item of each name",
    );
    left_for(
        "impl Point {\n  fn f(self) -> Int { 1 }\n}\n",
        "there is no type `Point` here to give a method: declare it, or correct the name",
    );
    left_for(
        "type A = { n: Int }\n\nimpl A {\n  fn f(self) -> Int { 1 }\n}\n\nfn g() { 1 + }\n",
        "another syntax error in the package comes first",
    );
}

/// An example in a doc comment is not the file's code: its report has no
/// fix, and the text is not read for one.
#[test]
fn an_example_is_not_rewritten() {
    let text = "module app\n\ntype A = { n: Int }\n\n/// ```\n/// impl A {\n///   fn f(self) -> Int { 1 }\n/// }\n/// ```\nfn g() {}\n";
    let files = check(&[("src/main.agl", text)]);
    let diags = &files[0].diagnostics;
    assert_eq!(diags.len(), 1, "{diags:?}");
    assert!(diags[0].fixes.is_empty());
}
