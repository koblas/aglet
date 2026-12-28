//! `agl query copies` (DOC-SPEC 10, "Copies in loops", and 14; design
//! 1000): lowers the package and asks the program for the writes that copy
//! a whole collection in a loop.

use crate::Report;
use crate::build::Build;
use agl_ir::Loc;
use agl_ir::query::copies::{LoopCopy, copies_in_loops};
use agl_syntax::span::LineCol;

/// What the query needs of a file besides the program.
#[derive(Default)]
pub(crate) struct FileCopies {
    /// Whether it is a source file of the root package, as written: not a
    /// test, a `spec/` file or a doc example.
    pub(crate) own: bool,
    /// Where each change of a get, change, put back that `agl check`
    /// reports starts and ends (`format-element-copy-redundant`).
    pub(crate) reported: Vec<(LineCol, LineCol)>,
}

impl FileCopies {
    fn reports(&self, at: Loc) -> bool {
        let at = (at.line, at.col);
        (self.reported.iter()).any(|(a, b)| (a.line, a.col) <= at && at < (b.line, b.col))
    }
}

/// The writes in the package `b` builds, outside its tests, that are found
/// to copy a whole collection in a loop, by position. `None` when the
/// package does not check: the report says why. Like
/// [`crate::build::lower_build`], call it on a large stack.
pub fn query_copies(b: Build) -> (Report, Option<Vec<LoopCopy>>) {
    let crate::Ran {
        report,
        program,
        copies,
        ..
    } = crate::build::run_build(
        b,
        crate::Want::Lower(crate::Checks::All),
        crate::Ask {
            copies: true,
            ..crate::Ask::default()
        },
        None,
    );
    let found = program.filter(|_| report.is_clean()).map(|p| {
        copies_in_loops(&p, |at| {
            (copies.get(at.file as usize)).is_some_and(|f| f.own && !f.reports(at))
        })
    });
    (report, found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PackageSource;

    /// What the query lists for `src`, each as `line op loop-line`.
    fn listed(src: String) -> Vec<String> {
        let run = move || {
            let package = PackageSource {
                manifest: b"[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2027\"\n"
                    .to_vec(),
                files: vec![("src/main.agl".to_string(), src.into_bytes())],
            };
            query_copies(crate::build::load_build(package, "/w/app", &mut |_, _| {
                None
            }))
        };
        let (report, found) = std::thread::Builder::new()
            .stack_size(agl_interp::STACK_SIZE)
            .spawn(run)
            .expect("the thread starts")
            .join()
            .expect("the query ends");
        let said: Vec<&str> = (report.files.iter().flat_map(|f| &f.diagnostics))
            .map(|d| d.message.as_str())
            .collect();
        (found.unwrap_or_else(|| panic!("{said:?}")).iter())
            .map(|c| format!("{} {} {}", c.line, c.op, c.loop_line))
            .collect()
    }

    /// `body`, whose first line is line 3, in a function that gets a list.
    fn in_fn(body: &str) -> Vec<String> {
        listed(format!(
            "module app\npub fn f(xs: List<Int>, rows: List<List<Int>>) -> Int {{\n{body}\n}}\n"
        ))
    }

    /// Every loop form, and every way out of a pass or round to the next.
    #[test]
    fn each_loop_form_is_judged() {
        let push = "var o = xs\no.push(1)\nn = n + o.len()";
        for (form, want) in [
            (format!("while n < 10 {{\n{push}\n}}"), vec!["6 push 4"]),
            (
                format!("while true {{\n{push}\nif n > 9 {{ break }}\n}}"),
                vec!["6 push 4"],
            ),
            (
                format!("for r in rows {{\nn = n + r.len()\n{push}\n}}"),
                vec!["7 push 4"],
            ),
            (
                format!(
                    "var q = rows\nwhile let Some(r) = q.pop() {{\nn = n + r.len()\n{push}\n}}"
                ),
                // `q` is shared with `rows` when the first pass pops it only.
                vec!["8 push 5"],
            ),
            // It never goes round.
            (format!("while true {{\n{push}\nbreak\n}}"), vec![]),
            (
                format!("for r in rows {{\nn = n + r.len()\n{push}\nreturn n\n}}"),
                vec![],
            ),
        ] {
            assert_eq!(
                in_fn(&format!("var n = 0\n{form}\nreturn n")),
                want,
                "{form}"
            );
        }
    }

    /// `break` and `continue` act on the loop they name. The write is
    /// followed by a way round the outer loop, and never the inner one.
    #[test]
    fn a_label_names_the_loop_that_goes_round() {
        let nest = |out: &str| {
            let label = if out.ends_with("rows") { "rows: " } else { "" };
            in_fn(&format!(
                "var n = 0\n{label}for i in 0..<9 {{\nfor j in 0..<9 {{\nvar o = xs\no.push(i)\n\
                 n = n + o.len() + j\n{out}\n}}\n}}\nreturn n"
            ))
        };
        assert_eq!(nest("continue rows"), ["7 push 4"]);
        assert_eq!(nest("break"), ["7 push 4"]);
        assert_eq!(nest("continue"), ["7 push 5"]);
        assert_eq!(nest("break rows"), [""; 0]);
        assert_eq!(nest("return n"), [""; 0]);
    }

    /// A name ends with its block, so what it held has one owner again.
    #[test]
    fn a_block_ends_its_names() {
        let body = |read: &str| {
            in_fn(&format!(
                "var o = [1]\nvar n = 0\nfor i in 0..<9 {{\nif i < 5 {{\nlet old = o\n\
                 n = n + old.len()\n}}\n{read}\no.push(i)\n}}\nreturn n + o.len()"
            ))
        };
        assert_eq!(body(""), [""; 0]);
        // Read after the write, `kept` is an owner there.
        assert_eq!(
            in_fn(
                "var o = [1]\nvar n = 0\nfor i in 0..<9 {\nlet kept = o\no.push(i)\n\
                 n = n + kept.len()\n}\nreturn n"
            ),
            ["7 push 5"]
        );
    }

    /// What a value was read out of stops owning it when it lets go.
    #[test]
    fn a_container_that_lets_go_is_no_owner() {
        let body = |then: &str| {
            in_fn(&format!(
                "var o = [1]\nvar h: List<List<Int>> = []\nvar n = 0\nfor i in 0..<9 {{\n\
                 o.push(i)\nh.push(o)\n{then}\nn = n + h.len()\n}}\nreturn n"
            ))
        };
        assert_eq!(body(""), ["7 push 6"]);
        assert_eq!(body("h = []"), [""; 0]);
        assert_eq!(body("if i > 5 { h = [] }"), [""; 0]);
        assert_eq!(body("let _ = h.pop()"), [""; 0]);
        assert_eq!(body("h.push(xs)"), ["7 push 6"]);
        // A copy of the container keeps it.
        assert_eq!(
            in_fn(
                "var o = [1]\nvar h: List<List<Int>> = []\nvar g = h\nvar n = 0\n\
                 for i in 0..<9 {\no.push(i)\nh.push(o)\ng = h\nh = []\nn = n + g.len()\n}\n\
                 return n"
            ),
            ["8 push 7"]
        );
    }

    /// The work grows with the size of a function: loops side by side, a
    /// long body and loops in loops each end, with each copy found. Loops
    /// nested far past what is written run out of steps, and still end.
    #[test]
    fn a_large_function_is_judged() {
        let copy = |i: usize| format!("var o{i} = xs\no{i}.push(1)\nn = n + o{i}.len()\n");
        let nest = |deep: usize| {
            let open: String = (0..deep)
                .map(|i| format!("for _ in 0..<2 {{\n{}", copy(i)))
                .collect();
            in_fn(&format!("var n = 0\n{open}{}return n", "}\n".repeat(deep))).len()
        };
        assert_eq!(nest(10), 10);
        assert!((10..60).contains(&nest(60)), "{}", nest(60));

        let flat: String = (0..1_000)
            .map(|i| format!("for _ in 0..<2 {{\n{}}}\n", copy(i)))
            .collect();
        assert_eq!(in_fn(&format!("var n = 0\n{flat}return n")).len(), 1_000);

        let long: String = (0..500).map(copy).collect();
        assert_eq!(
            in_fn(&format!("var n = 0\nfor _ in 0..<2 {{\n{long}}}\nreturn n")).len(),
            500
        );
    }
}
