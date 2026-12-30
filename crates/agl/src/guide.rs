//! `agl guide`: the core of the language (spec section 14), kept in `guide.md`,
//! and the topics that `agl explain <topic>` prints, one `## ` section each of
//! `topics.md`. Both print without their HTML comments. Comments hold the
//! hidden code blocks that pin claims for the guide's test without being
//! printed.

use serde_json::json;

/// The guide's source, comments included.
pub const SOURCE: &str = include_str!("guide.md");

/// The topics' source, in the guide's format, comments included. Each section
/// is one topic, headed by its name: one lower-case word, so it is never a
/// diagnostic's name, which has at least three.
pub const TOPICS: &str = include_str!("topics.md");

/// One `## ` section of the printed guide.
#[derive(Debug, PartialEq, Eq)]
pub struct Section {
    /// The heading's slug: lower-case words joined by `-`.
    pub id: String,
    pub title: String,
    /// The markdown under the heading, `###` subsections included, trimmed.
    pub body: String,
}

/// The printed guide split into its title and sections.
#[derive(Debug, PartialEq, Eq)]
pub struct Guide {
    pub title: String,
    pub sections: Vec<Section>,
}

impl Guide {
    /// One line of JSON: `{"title": …, "sections": [{"id", "title", "body"}]}`,
    /// sections in source order.
    pub fn to_json(&self) -> String {
        let sections: Vec<_> = self
            .sections
            .iter()
            .map(|s| json!({ "id": s.id, "title": s.title, "body": s.body }))
            .collect();
        json!({ "title": self.title, "sections": sections }).to_string()
    }
}

/// The topics, in source order.
pub fn topics() -> Result<Vec<Section>, String> {
    split(&strip(TOPICS)).map(|g| g.sections)
}

/// Whether `line` opens or closes a code fence. Every scanner of the guide
/// uses this one test.
pub fn is_fence(line: &str) -> bool {
    line.starts_with("```")
}

/// `src` with every `<!-- … -->` removed. A comment that ends its line takes
/// the spaces before it, and one that fills whole lines takes its lines with
/// it. Runs of blank lines outside code fences collapse to one, and the text
/// ends in one newline. An unclosed comment runs to the end.
pub fn strip(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut rest = src;
    while let Some(start) = rest.find("<!--") {
        let (before, from) = rest.split_at(start);
        out.push_str(before);
        rest = match from.find("-->") {
            Some(end) => from.get(end + 3..).unwrap_or(""),
            None => "",
        };
        if rest.is_empty() || rest.starts_with('\n') {
            let kept = out.trim_end_matches([' ', '\t']).len();
            out.truncate(kept);
        }
        // A comment that ends its line takes the line break with it, so a
        // comment on lines of its own leaves no blank line.
        if out.is_empty() || out.ends_with('\n') {
            rest = rest.strip_prefix('\n').unwrap_or(rest);
        }
    }
    out.push_str(rest);
    let mut text = String::with_capacity(out.len());
    let mut blank_run = 0;
    let mut in_fence = false;
    for line in out.lines() {
        if is_fence(line) {
            in_fence = !in_fence;
        }
        if line.trim().is_empty() && !in_fence {
            blank_run += 1;
            if blank_run > 1 || text.is_empty() {
                continue;
            }
        } else {
            blank_run = 0;
        }
        text.push_str(line);
        text.push('\n');
    }
    let trimmed = text.trim_end().len();
    text.truncate(trimmed);
    text.push('\n');
    text
}

/// The slug of a heading: letters and digits lower-cased, every run of
/// anything else one `-`, none at either end.
pub fn slug(title: &str) -> String {
    let mut id = String::new();
    for c in title.chars() {
        if c.is_ascii_alphanumeric() {
            id.push(c.to_ascii_lowercase());
        } else if !id.is_empty() && !id.ends_with('-') {
            id.push('-');
        }
    }
    while id.ends_with('-') {
        id.pop();
    }
    id
}

/// Splits printed guide text at its `## ` lines (outside code fences). The
/// text must start with one `# ` title line and hold nothing else before the
/// first section; `Err` says what is wrong with it.
pub fn split(text: &str) -> Result<Guide, String> {
    let mut lines = text.lines().skip_while(|l| l.trim().is_empty());
    let title = match lines.next().and_then(|l| l.strip_prefix("# ")) {
        Some(t) => t.trim().to_owned(),
        None => return Err("the guide does not start with a `# ` title line".to_owned()),
    };
    let mut sections: Vec<(String, Vec<&str>)> = Vec::new();
    let mut in_fence = false;
    for line in lines {
        if is_fence(line) {
            in_fence = !in_fence;
        }
        if !in_fence && let Some(heading) = line.strip_prefix("## ") {
            sections.push((heading.trim().to_owned(), Vec::new()));
            continue;
        }
        match sections.last_mut() {
            Some((_, body)) => body.push(line),
            None if line.trim().is_empty() => {}
            None => return Err(format!("text before the first `## ` heading: {line}")),
        }
    }
    let sections = sections
        .into_iter()
        .map(|(title, body)| Section {
            id: slug(&title),
            body: body.join("\n").trim().to_owned(),
            title,
        })
        .collect();
    Ok(Guide { title, sections })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_removes_comments_and_the_lines_they_fill() {
        let src = "# T\n\nkept <!-- inline --> text\n\n<!--\n```agl\nx\n```\n-->\n\nafter\n";
        assert_eq!(strip(src), "# T\n\nkept  text\n\nafter\n");
    }

    #[test]
    fn strip_leaves_no_space_where_a_comment_ended_a_line() {
        assert_eq!(strip("a <!-- c -->\nb  <!-- d\n-->\nc\n"), "a\nb\nc\n");
        assert_eq!(strip("a \t<!-- open\n"), "a\n");
    }

    #[test]
    fn strip_keeps_blank_lines_inside_a_fence() {
        let src = "# T\n\n\n```agl\nx\n\n\ny\n```\n\n\nz\n";
        assert_eq!(strip(src), "# T\n\n```agl\nx\n\n\ny\n```\n\nz\n");
    }

    #[test]
    fn strip_runs_an_unclosed_comment_to_the_end() {
        assert_eq!(strip("a\n<!-- open\nb\n"), "a\n");
    }

    #[test]
    fn split_takes_sections_in_order_with_their_bodies() {
        let g = split(
            "# Guide\n\n## Working in AGL\n\none\n\n### Sub\n\ntwo\n\n## Tests, too\nthree\n",
        )
        .unwrap();
        assert_eq!(g.title, "Guide");
        let ids: Vec<_> = g.sections.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["working-in-agl", "tests-too"]);
        assert_eq!(g.sections[0].body, "one\n\n### Sub\n\ntwo");
        assert_eq!(g.sections[1].body, "three");
    }

    #[test]
    fn split_ignores_a_heading_inside_a_fence() {
        let g = split("# G\n\n## A\n\n```text output\n## not a heading\n```\n").unwrap();
        assert_eq!(g.sections.len(), 1);
    }

    #[test]
    fn split_rejects_text_before_the_first_section() {
        let e = split("# G\n\nstray\n\n## A\n").unwrap_err();
        assert!(e.contains("stray"), "{e}");
        assert!(split("## A\n").is_err());
    }

    #[test]
    fn json_is_one_line_with_sections_in_order() {
        let g = split("# G\n\n## B b\n\nx\n\n## A\n\ny\n").unwrap();
        let line = g.to_json();
        assert!(!line.contains('\n'));
        let v: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["title"], "G");
        assert_eq!(v["sections"][0]["id"], "b-b");
        assert_eq!(v["sections"][1]["body"], "y");
    }

    #[test]
    fn the_shipped_guide_splits() {
        let g = split(&strip(SOURCE)).unwrap();
        assert!(!g.sections.is_empty());
    }
}
