//! `matching` patterns (DOC-SPEC 12; design 278): the subset's parser, a
//! Thompson NFA, and a Pike-style simulation that matches the whole text
//! in time linear in the text times the program, with no backtracking.
//!
//! A pattern is the *decoded* text of its literal: AGL's string escapes are
//! already applied, so the pattern escape `\.` is written `"\\."` in source.
//! The subset and the spelling of each construct are the choices of design
//! 278 ("Spec gaps"). Parsing, compiling and matching use explicit stacks
//! and a flat node arena, so a deeply nested pattern cannot overflow the
//! call stack.

use std::mem;

/// The most instructions a compiled pattern may hold, its final `Match`
/// included: an interim limit, not part of the subset (ruling #375).
pub const MAX_INSTRUCTIONS: usize = 10_000;

/// The characters written `\` + the character outside a class.
const META: [char; 14] = [
    '\\', '.', '[', ']', '(', ')', '|', '*', '+', '?', '{', '}', '^', '$',
];

/// The characters written `\` + the character inside a class.
const CLASS_META: [char; 5] = ['\\', ']', '[', '-', '^'];

/// The first construct outside the subset, scanning left to right.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatternError {
    /// What is wrong, naming the construct as written.
    pub message: String,
}

/// A compiled pattern. Two patterns are equal when their source texts are.
#[derive(Clone, Debug)]
pub struct Pattern {
    source: String,
    prog: Vec<Inst>,
    /// The classes `Inst::Class` indexes, each held once however often
    /// a counted repeat copies it.
    classes: Vec<Class>,
}

impl PartialEq for Pattern {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source
    }
}

/// One NFA instruction. Jump offsets are relative to the instruction, so a
/// fragment means the same wherever it is placed.
#[derive(Clone, Debug)]
enum Inst {
    Char(char),
    Any,
    /// An index into [`Pattern::classes`].
    Class(usize),
    /// Continue at both targets.
    Split(isize, isize),
    Jmp(isize),
    Match,
}

/// A class: sorted, disjoint, non-adjacent inclusive ranges.
#[derive(Clone, Debug)]
struct Class {
    negated: bool,
    ranges: Vec<(char, char)>,
}

impl Class {
    fn new(negated: bool, mut ranges: Vec<(char, char)>) -> Class {
        ranges.sort_unstable();
        let mut merged: Vec<(char, char)> = Vec::with_capacity(ranges.len());
        for (lo, hi) in ranges {
            match merged.last_mut() {
                Some(last) if u32::from(lo) <= u32::from(last.1).saturating_add(1) => {
                    last.1 = last.1.max(hi);
                }
                _ => merged.push((lo, hi)),
            }
        }
        Class {
            negated,
            ranges: merged,
        }
    }

    fn contains(&self, c: char) -> bool {
        let at = self.ranges.partition_point(|&(lo, _)| lo <= c);
        let inside = at
            .checked_sub(1)
            .and_then(|i| self.ranges.get(i))
            .is_some_and(|&(_, hi)| c <= hi);
        inside != self.negated
    }
}

/// A parsed pattern node; children always precede their parent in the
/// arena.
#[derive(Debug)]
enum Node {
    Lit(char),
    Any,
    Class {
        negated: bool,
        ranges: Vec<(char, char)>,
    },
    Concat(Vec<usize>),
    Alt(Vec<usize>),
    /// `min` copies, then `max - min` optional ones, or a loop for `None`;
    /// `written` is the quantifier as written.
    Repeat {
        node: usize,
        min: u32,
        max: Option<u32>,
        written: String,
    },
}

impl Pattern {
    /// Parses and compiles decoded pattern text `source`; the error names
    /// the first construct outside the subset.
    pub fn parse(source: &str) -> Result<Pattern, PatternError> {
        let mut p = Parser {
            text: source,
            chars: source.char_indices().collect(),
            i: 0,
            nodes: Vec::new(),
        };
        let root = p.parse()?;
        let (prog, classes) = compile(&mut p.nodes, root)?;
        Ok(Pattern {
            source: source.to_string(),
            prog,
            classes,
        })
    }

    /// The decoded pattern text.
    pub fn source(&self) -> &str {
        &self.source
    }

    /// Whether the pattern matches the whole of `text`, scalar by scalar.
    pub fn is_match(&self, text: &str) -> bool {
        let mut seen = vec![usize::MAX; self.prog.len()];
        let (mut now, mut next, mut work) = (Vec::new(), Vec::new(), Vec::new());
        self.add(&mut now, &mut seen, 0, 0, &mut work);
        for (step, c) in text.chars().enumerate() {
            if now.is_empty() {
                return false;
            }
            next.clear();
            let stamp = step + 1;
            for &pc in &now {
                let steps = match self.prog.get(pc) {
                    Some(Inst::Char(x)) => *x == c,
                    Some(Inst::Any) => true,
                    Some(Inst::Class(k)) => self.classes.get(*k).is_some_and(|k| k.contains(c)),
                    _ => false,
                };
                if steps {
                    self.add(&mut next, &mut seen, stamp, pc + 1, &mut work);
                }
            }
            mem::swap(&mut now, &mut next);
        }
        now.iter()
            .any(|&pc| matches!(self.prog.get(pc), Some(Inst::Match)))
    }

    /// Adds `pc` and every instruction reachable from it without reading
    /// a scalar to `list`, each once per `stamp`.
    fn add(
        &self,
        list: &mut Vec<usize>,
        seen: &mut [usize],
        stamp: usize,
        pc: usize,
        work: &mut Vec<usize>,
    ) {
        work.push(pc);
        while let Some(pc) = work.pop() {
            let Some(slot) = seen.get_mut(pc) else {
                continue;
            };
            if *slot == stamp {
                continue;
            }
            *slot = stamp;
            match self.prog.get(pc) {
                Some(Inst::Split(a, b)) => {
                    work.extend(pc.checked_add_signed(*b));
                    work.extend(pc.checked_add_signed(*a));
                }
                Some(Inst::Jmp(a)) => work.extend(pc.checked_add_signed(*a)),
                Some(_) => list.push(pc),
                None => {}
            }
        }
    }
}

/// An open group, or the whole pattern.
struct Frame {
    /// Whether a `(` opened it, rather than the start of the pattern.
    group: bool,
    /// Finished alternatives.
    alts: Vec<usize>,
    /// The current alternative's items.
    items: Vec<usize>,
    /// The quantifier that made the last item, as written.
    quantified: Option<String>,
}

impl Frame {
    fn new(group: bool) -> Frame {
        Frame {
            group,
            alts: Vec::new(),
            items: Vec::new(),
            quantified: None,
        }
    }
}

struct Parser<'a> {
    text: &'a str,
    chars: Vec<(usize, char)>,
    /// Index into `chars`.
    i: usize,
    nodes: Vec<Node>,
}

fn fail(construct: &str, why: &str) -> PatternError {
    PatternError {
        message: format!("`{construct}` is outside the `matching` subset: {why}"),
    }
}

/// Why a construct makes the pattern too large.
fn too_large() -> String {
    format!(
        "it makes the pattern compile to more than {MAX_INSTRUCTIONS} steps, the interim limit (#375)"
    )
}

impl Parser<'_> {
    fn ch(&self, i: usize) -> Option<char> {
        self.chars.get(i).map(|&(_, c)| c)
    }

    /// Byte offset of char `i`, or the text's end.
    fn pos(&self, i: usize) -> usize {
        self.chars.get(i).map_or(self.text.len(), |&(p, _)| p)
    }

    /// The text of chars `from..to`.
    fn slice(&self, from: usize, to: usize) -> &str {
        self.text.get(self.pos(from)..self.pos(to)).unwrap_or("")
    }

    fn push(&mut self, n: Node) -> usize {
        self.nodes.push(n);
        self.nodes.len() - 1
    }

    /// Parses the whole text into the arena; returns the root.
    fn parse(&mut self) -> Result<usize, PatternError> {
        let mut stack = vec![Frame::new(false)];
        while let Some(c) = self.ch(self.i) {
            match c {
                '(' => {
                    if self.ch(self.i + 1) == Some('?') {
                        return Err(self.lookaround());
                    }
                    self.i += 1;
                    stack.push(Frame::new(true));
                }
                ')' => {
                    let frame = match stack.pop() {
                        Some(f) if f.group => f,
                        _ => {
                            return Err(fail(
                                ")",
                                "it closes no group; write `\\)` for the character",
                            ));
                        }
                    };
                    if frame.alts.is_empty() && frame.items.is_empty() {
                        return Err(fail("()", "a group must hold something"));
                    }
                    let node = self.finish(frame)?;
                    let Some(top) = stack.last_mut() else {
                        return Err(fail(")", "it closes no group"));
                    };
                    top.items.push(node);
                    top.quantified = None;
                    self.i += 1;
                }
                '|' => {
                    let Some(top) = stack.last_mut() else { break };
                    if top.items.is_empty() {
                        return Err(empty_side());
                    }
                    let side = self.concat(mem::take(&mut top.items));
                    top.alts.push(side);
                    top.quantified = None;
                    self.i += 1;
                }
                '*' | '+' | '?' | '{' => {
                    let Some(top) = stack.last_mut() else { break };
                    self.quantifier(top, c)?;
                }
                _ => {
                    let atom = self.atom(c)?;
                    let node = self.push(atom);
                    if let Some(top) = stack.last_mut() {
                        top.items.push(node);
                        top.quantified = None;
                    }
                }
            }
        }
        let top = stack.pop();
        match (top, stack.is_empty()) {
            (Some(frame), true) => self.finish(frame),
            (Some(_), false) => Err(fail(
                "(",
                "this group is not closed; add `)`, or write `\\(` for the character",
            )),
            (None, _) => Ok(self.push(Node::Concat(Vec::new()))),
        }
    }

    /// The node a finished frame stands for.
    fn finish(&mut self, mut frame: Frame) -> Result<usize, PatternError> {
        if frame.alts.is_empty() {
            return Ok(self.concat(frame.items));
        }
        if frame.items.is_empty() {
            return Err(empty_side());
        }
        let last = self.concat(frame.items);
        frame.alts.push(last);
        Ok(self.push(Node::Alt(frame.alts)))
    }

    fn concat(&mut self, mut items: Vec<usize>) -> usize {
        match (items.pop(), items.is_empty()) {
            (Some(only), true) => only,
            (Some(last), false) => {
                items.push(last);
                self.push(Node::Concat(items))
            }
            (None, _) => self.push(Node::Concat(Vec::new())),
        }
    }

    /// A `(?` opener at `self.i`.
    fn lookaround(&self) -> PatternError {
        let after: String = [self.ch(self.i + 2), self.ch(self.i + 3)]
            .into_iter()
            .flatten()
            .collect();
        let ahead = "there is no lookahead, so that matching takes linear time";
        let behind = "there is no lookbehind, so that matching takes linear time";
        let (opener, why) = if after.starts_with('=') {
            ("(?=", ahead)
        } else if after.starts_with('!') {
            ("(?!", ahead)
        } else if after.starts_with("<=") {
            ("(?<=", behind)
        } else if after.starts_with("<!") {
            ("(?<!", behind)
        } else if after.starts_with(':') {
            (
                "(?:",
                "every group is plain and captures nothing; write `( )`",
            )
        } else {
            ("(?", "there are no group flags or other `(?` forms")
        };
        fail(opener, why)
    }

    /// The single-scalar construct at `c`, advancing past it.
    fn atom(&mut self, c: char) -> Result<Node, PatternError> {
        match c {
            '[' => self.class(),
            '.' => {
                self.i += 1;
                Ok(Node::Any)
            }
            '^' => Err(fail(
                "^",
                "a pattern already matches the whole text; write `\\^` for the character",
            )),
            '$' => Err(fail(
                "$",
                "a pattern already matches the whole text; write `\\$` for the character",
            )),
            ']' | '}' => Err(fail(
                if c == ']' { "]" } else { "}" },
                "it closes nothing; write it with a `\\` before it for the character",
            )),
            '\\' => match self.ch(self.i + 1) {
                None => Err(lone_backslash()),
                Some(e) if META.contains(&e) => {
                    self.i += 2;
                    Ok(Node::Lit(e))
                }
                Some(e) => {
                    let written = format!("\\{e}");
                    let why = match e {
                        '0'..='9' => {
                            "there are no backreferences, so that matching takes linear time"
                        }
                        'd' => "there are no shorthand classes; write `[0-9]`",
                        'w' => "there are no shorthand classes; write `[a-zA-Z0-9_]`",
                        '-' => "outside a class `-` is an ordinary character; write `-`",
                        _ => {
                            "outside a class, `\\` escapes only one of `\\ . [ ] ( ) | * + ? { } ^ $`"
                        }
                    };
                    Err(fail(&written, why))
                }
            },
            c => {
                self.i += 1;
                Ok(Node::Lit(c))
            }
        }
    }

    /// The class opened by the `[` at `self.i`.
    fn class(&mut self) -> Result<Node, PatternError> {
        let start = self.i;
        self.i += 1;
        let negated = self.ch(self.i) == Some('^');
        if negated {
            self.i += 1;
        }
        let mut ranges = Vec::new();
        loop {
            let Some(c) = self.ch(self.i) else {
                return Err(unclosed());
            };
            if c == ']' {
                if ranges.is_empty() {
                    let written = self.slice(start, self.i + 1).to_string();
                    return Err(fail(&written, "a class must hold at least one character"));
                }
                self.i += 1;
                return Ok(Node::Class { negated, ranges });
            }
            let from = self.i;
            let lo = self.class_scalar()?;
            if self.ch(self.i) != Some('-') {
                ranges.push((lo, lo));
                continue;
            }
            match self.ch(self.i + 1) {
                None => return Err(unclosed()),
                Some(']') => return Err(bare_dash()),
                Some(_) => self.i += 1,
            }
            let hi = self.class_scalar()?;
            if hi < lo {
                let written = self.slice(from, self.i).to_string();
                return Err(fail(
                    &written,
                    "the range runs backwards; write its lower end first",
                ));
            }
            ranges.push((lo, hi));
        }
    }

    /// One scalar of a class at `self.i`, escaped or not, advancing past
    /// it.
    fn class_scalar(&mut self) -> Result<char, PatternError> {
        match self.ch(self.i) {
            None => Err(unclosed()),
            Some('\\') => match self.ch(self.i + 1) {
                None => Err(lone_backslash()),
                Some(e) if CLASS_META.contains(&e) => {
                    self.i += 2;
                    Ok(e)
                }
                Some(e) => Err(fail(
                    &format!("\\{e}"),
                    &format!("inside a class only `\\ ] [ - ^` are escaped; write `{e}` as itself"),
                )),
            },
            Some('[') => Err(fail(
                "[",
                "a class cannot hold `[`, so there are no named classes such as `[:digit:]`; write `\\[` for the character",
            )),
            Some('-') => Err(bare_dash()),
            Some('^') => Err(fail(
                "^",
                "`^` negates a class only in its first place; write `\\^` for the character",
            )),
            Some(c) => {
                self.i += 1;
                Ok(c)
            }
        }
    }

    /// The quantifier `c` at `self.i`, applied to the last item of
    /// `frame`.
    fn quantifier(&mut self, frame: &mut Frame, c: char) -> Result<(), PatternError> {
        let start = self.i;
        let (min, max) = match c {
            '*' => (0, None),
            '+' => (1, None),
            '?' => (0, Some(1)),
            _ => self.count()?,
        };
        if c != '{' {
            self.i += 1;
        }
        let written = self.slice(start, self.i).to_string();
        if let Some(prev) = &frame.quantified {
            return Err(fail(
                &format!("{prev}{written}"),
                "a quantifier cannot follow another, so there are no lazy or possessive forms",
            ));
        }
        let Some(node) = frame.items.pop() else {
            return Err(fail(
                &written,
                "a quantifier must follow something to repeat; write it with a `\\` before it for the character",
            ));
        };
        let node = self.push(Node::Repeat {
            node,
            min,
            max,
            written: written.clone(),
        });
        frame.items.push(node);
        frame.quantified = Some(written);
        Ok(())
    }

    /// The count `{m}` or `{m,n}` whose `{` is at `self.i`, advancing past
    /// its `}`.
    fn count(&mut self) -> Result<(u32, Option<u32>), PatternError> {
        let open = self.i;
        let mut close = open + 1;
        loop {
            match self.ch(close) {
                None => {
                    return Err(fail(
                        "{",
                        "this count is not closed; write `{m}` or `{m,n}`, or `\\{` for the character",
                    ));
                }
                Some('}') => break,
                Some(_) => close += 1,
            }
        }
        let inner = self.slice(open + 1, close).to_string();
        let written = self.slice(open, close + 1).to_string();
        self.i = close + 1;
        let number = |s: &str| -> Result<Option<u32>, PatternError> {
            if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
                return Ok(None);
            }
            if s.len() > 1 && s.starts_with('0') {
                return Err(fail(&written, "a count is written without leading zeros"));
            }
            match s.parse::<u32>() {
                Ok(v) if usize::try_from(v).is_ok_and(|v| v <= MAX_INSTRUCTIONS) => Ok(Some(v)),
                _ => Err(fail(&written, &too_large())),
            }
        };
        let not_count = || {
            fail(
                &written,
                "a count is `{m}` or `{m,n}` in decimal digits with no spaces; write `\\{` for the character",
            )
        };
        match inner.split_once(',') {
            None => {
                let m = number(&inner)?.ok_or_else(not_count)?;
                Ok((m, Some(m)))
            }
            Some((a, b)) => match (number(a)?, number(b)?) {
                (Some(m), Some(n)) if m <= n => Ok((m, Some(n))),
                (Some(_), Some(_)) => Err(fail(
                    &written,
                    "the count runs backwards; write the smaller number first",
                )),
                (Some(_), None) if b.is_empty() => Err(fail(
                    &written,
                    "a count needs both ends; for no upper end write the copies then `*`, as in `a{2}a*`",
                )),
                (None, Some(_)) if a.is_empty() => {
                    Err(fail(&written, "a count needs both ends; write `{0,n}`"))
                }
                _ => Err(not_count()),
            },
        }
    }
}

fn empty_side() -> PatternError {
    fail(
        "|",
        "each side of `|` must hold something; write `a?` for an optional `a`",
    )
}

fn unclosed() -> PatternError {
    fail(
        "[",
        "this class is not closed; add `]`, or write `\\[` for the character",
    )
}

fn bare_dash() -> PatternError {
    fail(
        "-",
        "in a class `-` stands only between two characters, as in `a-z`; write `\\-` for the character",
    )
}

fn lone_backslash() -> PatternError {
    fail(
        "\\",
        "a pattern cannot end in a lone `\\`; write `\\\\` for a backslash",
    )
}

/// The program for node `root` of `nodes`, ending in `Match`, and its
/// classes. Sizes are computed before any repeat is expanded, and a node
/// under a `{0}` is not compiled. The error names the counted repeat that
/// first takes the program past [`MAX_INSTRUCTIONS`], or the pattern.
fn compile(nodes: &mut [Node], root: usize) -> Result<(Vec<Inst>, Vec<Class>), PatternError> {
    // A parent's index is above its children's: a backward pass reaches
    // each parent first, a forward pass each child first.
    let mut dead = vec![false; nodes.len()];
    for i in (0..nodes.len()).rev() {
        let kill = dead.get(i).copied().unwrap_or(true)
            || matches!(nodes.get(i), Some(Node::Repeat { max: Some(0), .. }));
        if !kill {
            continue;
        }
        for c in children(nodes.get(i)) {
            if let Some(d) = dead.get_mut(c) {
                *d = true;
            }
        }
    }
    let mut size = vec![0usize; nodes.len()];
    for i in 0..nodes.len() {
        if dead.get(i).copied().unwrap_or(true) {
            continue;
        }
        let of = |c: &usize| size.get(*c).copied().unwrap_or(0);
        let s = match nodes.get(i) {
            Some(Node::Lit(_) | Node::Any | Node::Class { .. }) => 1,
            Some(Node::Concat(xs)) => xs.iter().map(of).fold(0, usize::saturating_add),
            Some(Node::Alt(xs)) => xs
                .iter()
                .map(of)
                .fold(0, usize::saturating_add)
                .saturating_add(2usize.saturating_mul(xs.len().saturating_sub(1))),
            Some(Node::Repeat { node, min, max, .. }) => repeat_size(of(node), *min, *max),
            None => 0,
        };
        if s >= MAX_INSTRUCTIONS {
            return Err(match nodes.get(i) {
                Some(Node::Repeat { written, .. }) => fail(written, &too_large()),
                _ => PatternError {
                    message: format!(
                        "this pattern compiles to more than {MAX_INSTRUCTIONS} steps, the interim limit (#375); write it shorter"
                    ),
                },
            });
        }
        if let Some(slot) = size.get_mut(i) {
            *slot = s;
        }
    }
    let mut classes = Vec::new();
    let mut frags: Vec<Vec<Inst>> = (0..nodes.len()).map(|_| Vec::new()).collect();
    for i in 0..nodes.len() {
        if dead.get(i).copied().unwrap_or(true) {
            continue;
        }
        let mut take = |c: usize| frags.get_mut(c).map(mem::take).unwrap_or_default();
        let frag = match nodes.get_mut(i) {
            Some(Node::Lit(c)) => vec![Inst::Char(*c)],
            Some(Node::Any) => vec![Inst::Any],
            Some(Node::Class { negated, ranges }) => {
                classes.push(Class::new(*negated, mem::take(ranges)));
                vec![Inst::Class(classes.len() - 1)]
            }
            Some(Node::Concat(xs)) => xs.iter().flat_map(|&c| take(c)).collect(),
            Some(Node::Alt(xs)) => {
                let parts: Vec<Vec<Inst>> = xs.iter().map(|&c| take(c)).collect();
                alternation(parts)
            }
            Some(Node::Repeat { node, min, max, .. }) => repeat(&take(*node), *min, *max),
            None => Vec::new(),
        };
        if let Some(slot) = frags.get_mut(i) {
            *slot = frag;
        }
    }
    let mut prog = frags.get_mut(root).map(mem::take).unwrap_or_default();
    prog.push(Inst::Match);
    Ok((prog, classes))
}

fn children(n: Option<&Node>) -> Vec<usize> {
    match n {
        Some(Node::Concat(xs) | Node::Alt(xs)) => xs.clone(),
        Some(Node::Repeat { node, .. }) => vec![*node],
        _ => Vec::new(),
    }
}

/// The instructions [`repeat`] emits for a body of `n`.
fn repeat_size(n: usize, min: u32, max: Option<u32>) -> usize {
    if n == 0 {
        return 0;
    }
    let min = usize::try_from(min).unwrap_or(usize::MAX);
    let copies = n.saturating_mul(min);
    match max {
        None if min == 0 => n.saturating_add(2),
        None => copies.saturating_add(1),
        Some(max) => {
            let extra = usize::try_from(max)
                .unwrap_or(usize::MAX)
                .saturating_sub(min);
            copies.saturating_add(extra.saturating_mul(n.saturating_add(1)))
        }
    }
}

fn offset(n: usize) -> isize {
    isize::try_from(n).unwrap_or(isize::MAX)
}

/// `parts` as alternatives: a `Split` before each but the last, and a
/// `Jmp` to the end after each but the last.
fn alternation(parts: Vec<Vec<Inst>>) -> Vec<Inst> {
    let total: usize = parts.iter().map(|p| p.len() + 2).sum();
    let mut out = Vec::with_capacity(total);
    let count = parts.len();
    let mut rest = total.saturating_sub(2);
    for (k, part) in parts.into_iter().enumerate() {
        if k + 1 == count {
            out.extend(part);
            break;
        }
        let n = part.len();
        out.push(Inst::Split(1, offset(n + 2)));
        out.extend(part);
        // The Jmp's target is the end of the whole alternation.
        rest = rest.saturating_sub(n + 2);
        out.push(Inst::Jmp(offset(rest + 1)));
    }
    out
}

/// `body` `min` times, then `max - min` optional copies, or a loop when
/// `max` is `None`.
fn repeat(body: &[Inst], min: u32, max: Option<u32>) -> Vec<Inst> {
    let n = body.len();
    if n == 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for _ in 0..min {
        out.extend_from_slice(body);
    }
    match max {
        None if min == 0 => {
            out.push(Inst::Split(1, offset(n + 2)));
            out.extend_from_slice(body);
            out.push(Inst::Jmp(-offset(n + 1)));
        }
        None => out.push(Inst::Split(-offset(n), 1)),
        Some(max) => {
            for _ in min..max {
                out.push(Inst::Split(1, offset(n + 1)));
                out.extend_from_slice(body);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matches(p: &str, t: &str) -> bool {
        Pattern::parse(p).expect("pattern parses").is_match(t)
    }

    /// The construct an error names: its message's first code span.
    fn construct(p: &str) -> String {
        let m = Pattern::parse(p).expect_err("pattern is rejected").message;
        match m
            .strip_prefix('`')
            .and_then(|r| r.split_once("` is outside"))
        {
            Some((c, _)) => c.to_string(),
            None => m,
        }
    }

    #[test]
    fn whole_text_only() {
        assert!(matches("[A-Z]-[0-9]{3}", "A-123"));
        assert!(!matches("[A-Z]-[0-9]{3}", "A-1234"));
        assert!(!matches("[A-Z]-[0-9]{3}", "xA-123"));
        assert!(!matches("[A-Z]-[0-9]{3}", "A-12"));
    }

    #[test]
    fn each_construct() {
        assert!(matches("ab?c", "ac") && matches("ab?c", "abc"));
        assert!(matches("x*", "") && matches("x*", "xxx") && !matches("x*", "y"));
        assert!(matches("a+", "aaa") && !matches("a+", ""));
        assert!(matches("cat|dog", "dog") && !matches("cat|dog", "cow"));
        assert!(matches("(ab)+c", "ababc") && !matches("(ab)+c", "abac"));
        assert!(matches("a{2,4}", "aaaa") && !matches("a{2,4}", "a"));
        assert!(!matches("a{2,4}", "aaaaa"));
        assert!(matches("z{3}", "zzz") && !matches("z{3}", "zz"));
        assert!(matches("a{0}b", "b") && matches("(a|b){0,1}", ""));
        assert!(matches("[^0-9]+", "a b\n") && !matches("[^0-9]+", "ab1"));
        assert!(matches("a.c", "a\nc") && matches("a.c", "aλc"));
        assert!(matches("a|b|c", "c") && !matches("a|b|c", "d"));
    }

    #[test]
    fn alternatives_of_unequal_length() {
        for t in ["a", "bcd", "ef"] {
            assert!(matches("a|bcd|ef", t), "{t}");
        }
        for t in ["ab", "bc", "", "efa", "bcdef"] {
            assert!(!matches("a|bcd|ef", t), "{t}");
        }
        assert!(matches("(a|bc)+d", "abcad") && matches("(a|bc)+d", "bcd"));
        assert!(!matches("(a|bc)+d", "d") && !matches("(a|bc)+d", "abd"));
        assert!(matches("x(a{0}|b)", "x") && matches("x(a{0}|b)", "xb"));
        assert!(!matches("x(a{0}|b)", "xa"));
    }

    #[test]
    fn escapes_in_and_out_of_a_class() {
        assert!(matches(
            "\\.\\(\\)\\[\\]\\{\\}\\|\\*\\+\\?\\^\\$\\\\-",
            ".()[]{}|*+?^$\\-"
        ));
        assert!(matches("[\\]\\[\\^\\\\a.*|()$+?{}]+", "][^\\a.*|()$+?{}"));
        assert!(matches("[\\-a]+", "-a-") && matches("[a\\-]+", "a-a"));
        assert!(matches("[\\[-\\]]", "\\"));
    }

    #[test]
    fn classes_are_merged_and_shared() {
        let p = Pattern::parse("[c-ea-bx-zd]").expect("parses");
        let [class] = p.classes.as_slice() else {
            panic!("one class")
        };
        assert_eq!(class.ranges, vec![('a', 'e'), ('x', 'z')]);
        for (t, want) in [
            ("a", true),
            ("e", true),
            ("f", false),
            ("y", true),
            ("w", false),
        ] {
            assert_eq!(p.is_match(t), want, "{t}");
        }
        // A class with many ranges, copied by a count, is held once.
        let wide = format!("[{}]{{9999}}", "a-b".repeat(8000));
        let p = Pattern::parse(&wide).expect("parses");
        assert_eq!(p.classes.len(), 1);
        assert!(p.is_match(&format!("{}a", "ab".repeat(4999))));
        let negated = Pattern::parse("[^b-d]").expect("parses");
        assert!(negated.is_match("a") && !negated.is_match("c") && negated.is_match("e"));
    }

    #[test]
    fn scalars_not_bytes() {
        assert!(matches("[α-ω]+", "λογοσ"));
        assert!(!matches("[α-ω]+", "λόγος"));
        assert!(matches("...", "日本語"));
        assert!(matches("λ{2}", "λλ") && !matches("λ{2}", "λ"));
        assert_eq!(construct("λ{x}"), "{x}");
    }

    #[test]
    fn the_empty_pattern_matches_only_empty_text() {
        assert!(matches("", ""));
        assert!(!matches("", " "));
    }

    #[test]
    fn matching_is_linear_on_a_pathological_pattern() {
        // A backtracking matcher takes exponential time on these.
        let text = "a".repeat(200_000);
        assert!(!matches("(a*)*b", &text));
        assert!(!matches("(a|aa)+b", &text));
        assert!(matches("(a?){30}a{30}", &"a".repeat(30)));
    }

    #[test]
    fn escapes_outside_the_subset() {
        assert_eq!(construct("(a)\\1"), "\\1");
        assert_eq!(construct("\\d+"), "\\d");
        assert_eq!(construct("\\w"), "\\w");
        assert_eq!(construct("a\\b"), "\\b");
        assert_eq!(construct("\\p{L}"), "\\p");
        assert_eq!(construct("a\\-b"), "\\-");
        assert_eq!(construct("a\\"), "\\");
    }

    #[test]
    fn classes_outside_the_subset() {
        assert_eq!(construct("[]"), "[]");
        assert_eq!(construct("[^]"), "[^]");
        assert_eq!(construct("[z-a]"), "z-a");
        assert_eq!(construct("[ab"), "[");
        assert_eq!(construct("[[:digit:]]"), "[");
        assert_eq!(construct("[-a]"), "-");
        assert_eq!(construct("[a-]"), "-");
        assert_eq!(construct("[a-z-9]"), "-");
        assert_eq!(construct("[a^]"), "^");
        assert_eq!(construct("[\\.]"), "\\.");
        assert_eq!(construct("[a\\"), "\\");
    }

    #[test]
    fn groups_outside_the_subset() {
        assert_eq!(construct("a(?=b)"), "(?=");
        assert_eq!(construct("a(?!b)"), "(?!");
        assert_eq!(construct("(?<=b)a"), "(?<=");
        assert_eq!(construct("(?<!b)a"), "(?<!");
        assert_eq!(construct("(?:ab)+"), "(?:");
        assert_eq!(construct("(?i)ab"), "(?");
        assert_eq!(construct("a()"), "()");
        assert_eq!(construct("(ab"), "(");
        assert_eq!(construct("ab)"), ")");
    }

    #[test]
    fn alternation_needs_both_sides() {
        assert_eq!(construct("a|"), "|");
        assert_eq!(construct("|a"), "|");
        assert_eq!(construct("(|a)"), "|");
        assert_eq!(construct("(a|)"), "|");
    }

    #[test]
    fn quantifiers_outside_the_subset() {
        assert_eq!(construct("a*?"), "*?");
        assert_eq!(construct("a++"), "++");
        assert_eq!(construct("a{2}*"), "{2}*");
        assert_eq!(construct("*a"), "*");
        assert_eq!(construct("(+a)"), "+");
        assert_eq!(construct("a{3,1}"), "{3,1}");
        assert_eq!(construct("a{2,}"), "{2,}");
        assert_eq!(construct("a{,2}"), "{,2}");
        assert_eq!(construct("a{x}"), "{x}");
        assert_eq!(construct("a{ 2}"), "{ 2}");
        assert_eq!(construct("a{1,x}"), "{1,x}");
        assert_eq!(construct("a{,}"), "{,}");
        assert_eq!(construct("a{1,2,3}"), "{1,2,3}");
        assert_eq!(construct("a{"), "{");
        assert_eq!(construct("a{01}"), "{01}");
        assert_eq!(construct("a{0,05}"), "{0,05}");
        assert!(matches("a{0}", "") && matches("a{0,0}", "") && matches("a{10}", &"a".repeat(10)));
        assert_eq!(construct("a}"), "}");
        assert_eq!(construct("a]"), "]");
    }

    #[test]
    fn anchors_and_the_first_construct() {
        assert_eq!(construct("^abc"), "^");
        assert_eq!(construct("abc$"), "$");
        assert_eq!(construct("^\\d"), "^");
    }

    #[test]
    fn the_size_limit() {
        assert!(Pattern::parse("a{1000}").is_ok());
        // 9 999 copies and `Match` fit; one more copy is over.
        assert!(matches("a{9999}", &"a".repeat(9999)));
        assert_eq!(construct("a{10000}"), "{10000}");
        // Ten scalars a thousand times, then `Match`: one over.
        assert_eq!(construct("(abcdefghij){1000}"), "{1000}");
        assert_eq!(construct("((a{1000}){1000}){1000}"), "{1000}");
        assert_eq!(construct("a{99999999999}"), "{99999999999}");
        assert!(construct("a{5000}b{5000}").starts_with("this pattern compiles"));
        // A body repeated zero times is not compiled.
        assert!(Pattern::parse("((a{1000}){1000}){0}b").is_ok());
        assert!(matches("((a{1000}){1000}){0}b", "b"));
    }

    #[test]
    fn deep_nesting_does_not_overflow() {
        let deep = format!("{}a{}", "(".repeat(100_000), ")".repeat(100_000));
        assert!(matches(&deep, "a"));
        let open = "(".repeat(100_000);
        assert_eq!(construct(&open), "(");
    }
}
