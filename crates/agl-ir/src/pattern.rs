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

/// The most atoms a pattern may hold (DOC-SPEC 12): an atom is a literal
/// scalar, a class or `.`, and a repetition counts as many copies of its
/// operand as its upper bound, one for `*` and `+`.
///
/// Compiled, a pattern of `a` atoms holds at most `7a + 1` instructions:
/// the compiler drops operands with no atom, keeps `{1}` as its operand,
/// and folds `?`, `*` and `+` of one another into one, so every `Split`
/// and `Jmp` is paid for by atoms beside or under it.
pub const MAX_ATOMS: u64 = 10_000;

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
    /// For each instruction, the fewest scalars read on a way from it to
    /// `Match`; `u32::MAX` when there is none. What [`Pattern::walk`]
    /// steers by.
    to_match: Vec<u32>,
}

/// A pattern's compiled program, as [`Pattern::nfa`] copies it out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Nfa {
    /// Instruction 0 is the start.
    pub insts: Vec<NfaInst>,
    /// The classes [`NfaInst::Class`] indexes.
    pub classes: Vec<NfaClass>,
}

/// One instruction of an [`Nfa`]. Jump offsets are relative to the
/// instruction that holds them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NfaInst {
    /// Reads this scalar.
    Char(char),
    /// Reads any scalar.
    Any,
    /// Reads a scalar of class `k`.
    Class(u32),
    /// Continues at both offsets.
    Split(i32, i32),
    /// Continues at the offset.
    Jmp(i32),
    /// The whole text matched when reached after its last scalar.
    Match,
}

/// A class of an [`Nfa`]: sorted, disjoint inclusive ranges, the class
/// their complement when `negated`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NfaClass {
    pub negated: bool,
    pub ranges: Vec<(char, char)>,
}

/// What a [`Pattern::walk`] draws from: its caller's generator.
pub trait Draws {
    /// A number in `0..n`, uniform; `n` is at least 1.
    fn below(&mut self, n: u64) -> u64;
    /// A scalar as an unconstrained generated `String` draws one.
    fn scalar(&mut self) -> char;
}

/// The printable ASCII scalars, which a class member is drawn from first.
const PRINTABLE: (char, char) = (' ', '~');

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
    /// `ranges` within printable ASCII, which [`Class::draw`] draws from
    /// first.
    printable: Vec<(char, char)>,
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
        let printable = merged
            .iter()
            .filter_map(|&(lo, hi)| {
                let (lo, hi) = (lo.max(PRINTABLE.0), hi.min(PRINTABLE.1));
                (lo <= hi).then_some((lo, hi))
            })
            .collect();
        Class {
            negated,
            ranges: merged,
            printable,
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

    /// A member drawn by `d`: nine in ten from the printable ASCII
    /// members when there are any, else from all of them; `None` when the
    /// class has none a few draws or a short scan find.
    fn draw(&self, d: &mut dyn Draws) -> Option<char> {
        if self.negated {
            for _ in 0..32 {
                let c = if d.below(10) == 0 {
                    d.scalar()
                } else {
                    char::from_u32(u32::from(PRINTABLE.0) + u32::try_from(d.below(95)).ok()?)?
                };
                if self.contains(c) {
                    return Some(c);
                }
            }
            return (0u32..0x3000)
                .filter_map(char::from_u32)
                .find(|&c| self.contains(c));
        }
        let from = if !self.printable.is_empty() && d.below(10) != 0 {
            &self.printable
        } else {
            &self.ranges
        };
        let size = |&(lo, hi): &(char, char)| u64::from(u32::from(hi) - u32::from(lo)) + 1;
        let total: u64 = from.iter().map(size).sum();
        if total == 0 {
            return None;
        }
        let mut k = d.below(total);
        for r in from {
            let n = size(r);
            if k < n {
                let at = u32::from(r.0) + u32::try_from(k).ok()?;
                // A range across the surrogates may land in them.
                return char::from_u32(at).or(Some(r.0));
            }
            k -= n;
        }
        None
    }
}

/// For each instruction of `prog`, the fewest scalars read on a way from
/// it to `Match` (`u32::MAX` for none): a 0-1 breadth-first search over
/// the reversed program.
fn distances(prog: &[Inst]) -> Vec<u32> {
    let n = prog.len();
    let mut back: Vec<Vec<(usize, u32)>> = vec![Vec::new(); n];
    let mut add = |from: usize, to: Option<usize>, w: u32| {
        if let Some(slot) = to.filter(|&t| t < n).and_then(|t| back.get_mut(t)) {
            slot.push((from, w));
        }
    };
    let mut queue = std::collections::VecDeque::new();
    let mut dist = vec![u32::MAX; n];
    for (pc, inst) in prog.iter().enumerate() {
        match inst {
            Inst::Char(_) | Inst::Any | Inst::Class(_) => add(pc, pc.checked_add(1), 1),
            Inst::Split(a, b) => {
                add(pc, pc.checked_add_signed(*a), 0);
                add(pc, pc.checked_add_signed(*b), 0);
            }
            Inst::Jmp(a) => add(pc, pc.checked_add_signed(*a), 0),
            Inst::Match => {
                if let Some(d) = dist.get_mut(pc) {
                    *d = 0;
                }
                queue.push_back(pc);
            }
        }
    }
    while let Some(pc) = queue.pop_front() {
        let here = dist.get(pc).copied().unwrap_or(u32::MAX);
        for &(from, w) in back.get(pc).map(Vec::as_slice).unwrap_or_default() {
            let via = here.saturating_add(w);
            if let Some(d) = dist.get_mut(from)
                && via < *d
            {
                *d = via;
                if w == 0 {
                    queue.push_front(from);
                } else {
                    queue.push_back(from);
                }
            }
        }
    }
    dist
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
        let to_match = distances(&prog);
        Ok(Pattern {
            source: source.to_string(),
            prog,
            classes,
            to_match,
        })
    }

    /// A text the pattern matches, made by a random walk over its program
    /// (design 427), or `None` when the walk takes more than `max_steps`
    /// instructions or meets a class with no member. Below `target`
    /// scalars, a split avoids the branch that can reach `Match` reading
    /// nothing more when the other must read; otherwise it draws a
    /// branch. At or past `target` it takes the branch nearer `Match`.
    /// `.` and classes draw a member, printable ASCII first.
    pub fn walk(&self, target: usize, max_steps: usize, d: &mut dyn Draws) -> Option<String> {
        let mut out = String::new();
        let mut len = 0usize;
        let mut pc = 0usize;
        let dist = |pc: Option<usize>| {
            pc.and_then(|p| self.to_match.get(p).copied())
                .unwrap_or(u32::MAX)
        };
        for _ in 0..max_steps {
            match self.prog.get(pc)? {
                Inst::Match => return Some(out),
                Inst::Char(c) => {
                    out.push(*c);
                    len += 1;
                    pc += 1;
                }
                Inst::Any => {
                    out.push(d.scalar());
                    len += 1;
                    pc += 1;
                }
                Inst::Class(k) => {
                    out.push(self.classes.get(*k)?.draw(d)?);
                    len += 1;
                    pc += 1;
                }
                Inst::Jmp(a) => pc = pc.checked_add_signed(*a)?,
                Inst::Split(a, b) => {
                    let (x, y) = (pc.checked_add_signed(*a), pc.checked_add_signed(*b));
                    let (dx, dy) = (dist(x), dist(y));
                    let second = if dx == u32::MAX || dy == u32::MAX {
                        dx == u32::MAX
                    } else if len >= target {
                        dy < dx
                    } else if dx == 0 && dy > 0 {
                        true
                    } else if dy == 0 && dx > 0 {
                        false
                    } else {
                        d.below(2) == 1
                    };
                    pc = if second { y? } else { x? };
                }
            }
        }
        None
    }

    /// The decoded pattern text.
    pub fn source(&self) -> &str {
        &self.source
    }

    /// A copy of the compiled program, for a backend that runs it outside
    /// this crate (design 814): the same instructions [`Pattern::is_match`]
    /// simulates.
    pub fn nfa(&self) -> Nfa {
        let off = |x: isize| i32::try_from(x).unwrap_or(i32::MAX);
        let insts = self
            .prog
            .iter()
            .map(|i| match i {
                Inst::Char(c) => NfaInst::Char(*c),
                Inst::Any => NfaInst::Any,
                Inst::Class(k) => NfaInst::Class(u32::try_from(*k).unwrap_or(u32::MAX)),
                Inst::Split(a, b) => NfaInst::Split(off(*a), off(*b)),
                Inst::Jmp(a) => NfaInst::Jmp(off(*a)),
                Inst::Match => NfaInst::Match,
            })
            .collect();
        let classes = self
            .classes
            .iter()
            .map(|c| NfaClass {
                negated: c.negated,
                ranges: c.ranges.clone(),
            })
            .collect();
        Nfa { insts, classes }
    }

    /// Whether the pattern matches the whole of `text`, scalar by scalar.
    /// The state sets are this thread's, kept from call to call, so a
    /// pattern checked once per item of a list allocates them once (#387).
    pub fn is_match(&self, text: &str) -> bool {
        SCRATCH.with(|cell| match cell.try_borrow_mut() {
            Ok(mut scratch) => self.run(&mut scratch, text),
            Err(_) => self.run(&mut Scratch::default(), text),
        })
    }

    fn run(&self, s: &mut Scratch, text: &str) -> bool {
        // A step's stamp is `base + step`; the stamps an earlier call left
        // in `seen` are all below `base`, so none reads as this call's. A
        // text has no more scalars than bytes.
        let steps = text.len();
        let base = match s
            .next_base
            .checked_add(steps)
            .and_then(|end| end.checked_add(1))
        {
            Some(end) => mem::replace(&mut s.next_base, end),
            None => {
                s.seen.clear();
                s.next_base = steps.saturating_add(1);
                0
            }
        };
        if s.seen.len() < self.prog.len() {
            s.seen.resize(self.prog.len(), usize::MAX);
        }
        let Scratch {
            seen,
            now,
            next,
            work,
            ..
        } = s;
        now.clear();
        work.clear();
        self.add(now, seen, base, 0, work);
        for (step, c) in text.chars().enumerate() {
            if now.is_empty() {
                return false;
            }
            next.clear();
            let stamp = base + step + 1;
            for &pc in now.iter() {
                let steps = match self.prog.get(pc) {
                    Some(Inst::Char(x)) => *x == c,
                    Some(Inst::Any) => true,
                    Some(Inst::Class(k)) => self.classes.get(*k).is_some_and(|k| k.contains(c)),
                    _ => false,
                };
                if steps {
                    self.add(next, seen, stamp, pc + 1, work);
                }
            }
            mem::swap(now, next);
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

/// The state sets of a match, kept per thread (#387). `seen[pc]` is the
/// stamp of the step that last added `pc`; `usize::MAX` is never one.
#[derive(Default)]
struct Scratch {
    seen: Vec<usize>,
    now: Vec<usize>,
    next: Vec<usize>,
    work: Vec<usize>,
    /// The first stamp the next call may use.
    next_base: usize,
}

thread_local! {
    static SCRATCH: std::cell::RefCell<Scratch> = std::cell::RefCell::default();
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

/// Why a repetition makes the pattern too large.
fn too_large() -> String {
    format!(
        "it makes the pattern too large, over {MAX_ATOMS} atoms with each repetition counted at its upper bound"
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
            // A count past `u32` is past the atom limit too, unless its
            // operand has no atom.
            Ok(Some(s.parse::<u32>().unwrap_or(u32::MAX)))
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
            // One spelling per repetition (DOC-SPEC 12).
            Some((a, b)) => match (number(a)?, number(b)?) {
                (Some(0), Some(1)) => Err(fail(
                    &written,
                    "each repetition has one spelling; write `?`",
                )),
                (Some(1), Some(1)) => Err(fail(
                    &written,
                    "each repetition has one spelling; write the atom itself",
                )),
                (Some(m), Some(n)) if m == n => Err(fail(
                    &written,
                    &format!("each repetition has one spelling; write `{{{m}}}`"),
                )),
                (Some(m), Some(n)) if m < n => Ok((m, Some(n))),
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
/// classes. Atoms are counted before any repeat is expanded, and a node
/// under a `{0}` is neither counted nor compiled. The error names the
/// repetition that first takes the count past [`MAX_ATOMS`], or the
/// pattern when only a sum of parts does.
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
    let mut atoms = vec![0u64; nodes.len()];
    for i in 0..nodes.len() {
        if dead.get(i).copied().unwrap_or(true) {
            continue;
        }
        let of = |c: &usize| atoms.get(*c).copied().unwrap_or(0);
        let a = match nodes.get(i) {
            Some(Node::Lit(_) | Node::Any | Node::Class { .. }) => 1,
            Some(Node::Concat(xs) | Node::Alt(xs)) => {
                xs.iter().map(of).fold(0, u64::saturating_add)
            }
            Some(Node::Repeat { node, max, .. }) => {
                of(node).saturating_mul(max.map_or(1, u64::from))
            }
            None => 0,
        };
        if a > MAX_ATOMS {
            return Err(match nodes.get(i) {
                Some(Node::Repeat { written, .. }) => fail(written, &too_large()),
                _ => PatternError {
                    message: format!(
                        "this pattern is too large: it holds more than {MAX_ATOMS} atoms, counting each repetition at its upper bound"
                    ),
                },
            });
        }
        if let Some(slot) = atoms.get_mut(i) {
            *slot = a;
        }
    }
    let mut classes = Vec::new();
    let mut frags: Vec<Frag> = (0..nodes.len()).map(|_| Frag::empty()).collect();
    for i in 0..nodes.len() {
        // A node with no atom matches only the empty text: it compiles to
        // nothing.
        if dead.get(i).copied().unwrap_or(true) || atoms.get(i).is_none_or(|&a| a == 0) {
            continue;
        }
        let mut take = |c: usize| {
            frags
                .get_mut(c)
                .map(|f| mem::replace(f, Frag::empty()))
                .unwrap_or_else(Frag::empty)
        };
        let frag = match nodes.get_mut(i) {
            Some(Node::Lit(c)) => Frag::Plain(vec![Inst::Char(*c)]),
            Some(Node::Any) => Frag::Plain(vec![Inst::Any]),
            Some(Node::Class { negated, ranges }) => {
                classes.push(Class::new(*negated, mem::take(ranges)));
                Frag::Plain(vec![Inst::Class(classes.len() - 1)])
            }
            Some(Node::Concat(xs)) => {
                let mut parts: Vec<Frag> = xs
                    .iter()
                    .map(|&c| take(c))
                    .filter(|f| !f.is_empty())
                    .collect();
                match (parts.pop(), parts.is_empty()) {
                    (Some(only), true) => only,
                    (Some(last), false) => {
                        parts.push(last);
                        Frag::Plain(parts.into_iter().flat_map(Frag::into_insts).collect())
                    }
                    (None, _) => Frag::empty(),
                }
            }
            Some(Node::Alt(xs)) => {
                let all = xs.len();
                let mut parts: Vec<Frag> = xs
                    .iter()
                    .map(|&c| take(c))
                    .filter(|f| !f.is_empty())
                    .collect();
                // A side with no atom matches only the empty text, so the
                // others are optional.
                let optional = parts.len() < all;
                let alt = match (parts.pop(), parts.is_empty()) {
                    (Some(only), true) => only,
                    (Some(last), false) => {
                        parts.push(last);
                        Frag::Plain(alternation(
                            parts.into_iter().map(Frag::into_insts).collect(),
                        ))
                    }
                    (None, _) => Frag::empty(),
                };
                if optional && !alt.is_empty() {
                    alt.wrap(Unary::Opt)
                } else {
                    alt
                }
            }
            Some(Node::Repeat { node, min, max, .. }) => {
                let body = take(*node);
                match (Unary::of(*min, *max), (*min, *max)) {
                    _ if body.is_empty() => body,
                    (Some(u), _) => body.wrap(u),
                    (None, (1, Some(1))) => body,
                    (None, (min, max)) => Frag::Plain(repeat(&body.into_insts(), min, max)),
                }
            }
            None => Frag::empty(),
        };
        if let Some(slot) = frags.get_mut(i) {
            *slot = frag;
        }
    }
    let mut prog = frags
        .get_mut(root)
        .map(|f| mem::replace(f, Frag::empty()).into_insts())
        .unwrap_or_default();
    prog.push(Inst::Match);
    Ok((prog, classes))
}

/// `?`, `*` or `+`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Unary {
    Opt,
    Star,
    Plus,
}

impl Unary {
    fn of(min: u32, max: Option<u32>) -> Option<Unary> {
        match (min, max) {
            (0, Some(1)) => Some(Unary::Opt),
            (0, None) => Some(Unary::Star),
            (1, None) => Some(Unary::Plus),
            _ => None,
        }
    }
}

/// A compiled node. A `?`, `*` or `+` keeps its operand apart, so one of
/// them over another folds into one (`(x?)+` is `x*`) instead of nesting.
enum Frag {
    Plain(Vec<Inst>),
    /// A unary repetition of a non-empty core.
    Unary(Unary, Vec<Inst>),
}

impl Frag {
    fn empty() -> Frag {
        Frag::Plain(Vec::new())
    }

    fn is_empty(&self) -> bool {
        matches!(self, Frag::Plain(v) if v.is_empty())
    }

    /// `self` repeated by `outer`; `self` must not be empty.
    fn wrap(self, outer: Unary) -> Frag {
        match self {
            Frag::Unary(inner, core) if inner == outer => Frag::Unary(inner, core),
            Frag::Unary(_, core) => Frag::Unary(Unary::Star, core),
            Frag::Plain(core) => Frag::Unary(outer, core),
        }
    }

    fn into_insts(self) -> Vec<Inst> {
        match self {
            Frag::Plain(v) => v,
            Frag::Unary(Unary::Opt, core) => repeat(&core, 0, Some(1)),
            Frag::Unary(Unary::Star, core) => repeat(&core, 0, None),
            Frag::Unary(Unary::Plus, core) => repeat(&core, 1, None),
        }
    }
}

fn children(n: Option<&Node>) -> Vec<usize> {
    match n {
        Some(Node::Concat(xs) | Node::Alt(xs)) => xs.clone(),
        Some(Node::Repeat { node, .. }) => vec![*node],
        _ => Vec::new(),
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
    fn kept_state_sets_do_not_leak_between_calls() {
        // Programs of different sizes and texts of different lengths, in
        // turn on one thread's scratch: each answer is the fresh one.
        let big = Pattern::parse("(a|b){0,40}c").expect("parses");
        let small = Pattern::parse("ab").expect("parses");
        let long = format!("{}c", "ab".repeat(20));
        for _ in 0..3 {
            assert!(big.is_match(&long));
            assert!(!big.is_match("abx"));
            assert!(small.is_match("ab"));
            assert!(!small.is_match("a"));
            assert!(big.is_match("c"));
            assert!(!big.is_match(""));
            assert!(small.is_match("ab") && !small.is_match("abab"));
        }
        // A stamp count that would overflow starts the stamps again.
        SCRATCH.with(|c| c.borrow_mut().next_base = usize::MAX - 2);
        assert!(small.is_match("ab"));
        assert!(!small.is_match("ba"));
        assert!(big.is_match("abc"));
        // A borrowed scratch (a nested call) falls back to fresh sets.
        SCRATCH.with(|c| {
            let _held = c.borrow_mut();
            assert!(small.is_match("ab") && !small.is_match("b"));
        });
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
        assert!(matches("a{0}b", "b") && matches("(a|b)?", ""));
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
        assert!(matches("a{0}", "") && matches("a{1}", "a") && matches("a{10}", &"a".repeat(10)));
        assert!(matches("a{2,3}", "aaa") && !matches("a{2,3}", "a"));
        assert_eq!(construct("a}"), "}");
        assert_eq!(construct("a]"), "]");
    }

    #[test]
    fn one_spelling_per_repetition() {
        let why = |p: &str| Pattern::parse(p).expect_err("rejected").message;
        assert_eq!(construct("a{0,1}"), "{0,1}");
        assert!(why("a{0,1}").ends_with("write `?`"));
        assert_eq!(construct("a{1,1}"), "{1,1}");
        assert!(why("a{1,1}").ends_with("write the atom itself"));
        assert_eq!(construct("a{3,3}"), "{3,3}");
        assert!(why("a{3,3}").ends_with("write `{3}`"));
        assert_eq!(construct("a{0,0}"), "{0,0}");
        assert!(why("a{0,0}").ends_with("write `{0}`"));
    }

    #[test]
    fn folded_repetitions_keep_their_meaning() {
        assert!(matches("(a?)+", "") && matches("(a?)+", "aaa"));
        assert!(matches("(a+)?", "") && matches("(a+)?", "aa"));
        assert!(matches("(a+)+", "aa") && !matches("(a+)+", ""));
        assert!(matches("(a?)?", "a") && !matches("(a?)?", "aa"));
        assert!(matches("((a?){1})+", "aa"));
        assert!(matches("(a|b{0})", "") && matches("(a|b{0})", "a"));
        assert!(matches("(a|b{0}){2}", "aa") && matches("(a|b{0}){2}", "a"));
        assert!(!matches("(a|b{0}){2}", "aaa"));
        assert!(matches("x(a{0}b{0})y", "xy"));
    }

    #[test]
    fn anchors_and_the_first_construct() {
        assert_eq!(construct("^abc"), "^");
        assert_eq!(construct("abc$"), "$");
        assert_eq!(construct("^\\d"), "^");
    }

    #[test]
    fn the_atom_limit() {
        // Exactly 10 000 atoms fit; one more is over.
        assert!(matches("a{10000}", &"a".repeat(10_000)));
        assert!(matches("(abcdefghij){1000}", &"abcdefghij".repeat(1000)));
        assert!(matches("(a?){10000}", ""));
        assert_eq!(construct("a{10001}"), "{10001}");
        // The repetition that takes the count over is named.
        assert_eq!(construct("(a{1000}){1000}"), "{1000}");
        assert_eq!(construct("((a{1000}){1000}){1000}"), "{1000}");
        assert_eq!(construct("a{99999999999}"), "{99999999999}");
        // `*` and `+` count their operand once.
        assert!(Pattern::parse("(a{10000})*").is_ok());
        // Over only in total: the pattern is named.
        assert!(construct("a{5000}b{5001}").starts_with("this pattern is too large"));
        assert!(construct("a{6000}|b{6000}").starts_with("this pattern is too large"));
        // A body repeated zero times is neither counted nor compiled.
        assert!(matches("((a{1000}){1000}){0}b", "b"));
        assert!(matches("(a{0}|b{0}){99999999999}c", "c"));
    }

    #[test]
    fn instructions_stay_within_seven_per_atom() {
        let deep_opt = format!("{}a{}", "(".repeat(2000), ")?".repeat(2000));
        let deep_alt = format!("{}a{}", "(".repeat(2000), "|b{0})".repeat(2000));
        let star_alt = format!("{}a{}", "(".repeat(500), "*|b*)".repeat(500));
        for (p, atoms) in [
            (format!("({deep_opt}){{10000}}"), 10_000),
            (format!("({deep_alt}){{10000}}"), 10_000),
            (format!("({star_alt}){{19}}"), 501 * 19),
            ("(a{0}|b{0}){10000}".to_string(), 0),
            ("((a?)+(b*)?){5000}".to_string(), 10_000),
        ] {
            let prog = Pattern::parse(&p).expect("parses").prog.len();
            assert!(
                prog <= 7 * atoms + 1,
                "{prog} instructions for {atoms} atoms"
            );
        }
    }

    #[test]
    fn deep_nesting_does_not_overflow() {
        let deep = format!("{}a{}", "(".repeat(100_000), ")".repeat(100_000));
        assert!(matches(&deep, "a"));
        let open = "(".repeat(100_000);
        assert_eq!(construct(&open), "(");
    }

    /// A small linear congruential stream, enough to vary the walks.
    struct Lcg(u64);

    impl Draws for Lcg {
        fn below(&mut self, n: u64) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 33) % n
        }
        fn scalar(&mut self) -> char {
            'é'
        }
    }

    #[test]
    fn a_walk_reaches_its_target_and_stops_there() {
        let p = Pattern::parse("[a-z]+").unwrap();
        let mut d = Lcg(7);
        for t in [1, 5, 35] {
            let s = p.walk(t, 4_096, &mut d).unwrap();
            assert_eq!(s.chars().count(), t);
            assert!(p.is_match(&s), "{s}");
        }
        // Below the target, a loop's exit is avoided only while another
        // branch must read.
        let p = Pattern::parse("[a-z]+@[a-z]+").unwrap();
        for _ in 0..20 {
            let s = p.walk(12, 4_096, &mut d).unwrap();
            assert!(p.is_match(&s) && s.chars().count() >= 12, "{s}");
        }
    }

    #[test]
    fn walks_match_every_construct() {
        let mut d = Lcg(3);
        for src in [
            "[A-Z]-[0-9]{3}",
            "(ab|c)*d?",
            "[^0-9]+",
            "a.c",
            "x{2,5}",
            "",
            "(a|b)?",
        ] {
            let p = Pattern::parse(src).unwrap();
            for t in 0..6 {
                let s = p.walk(t, 4_096, &mut d).unwrap();
                assert!(p.is_match(&s), "{src}: {s:?}");
            }
        }
    }

    #[test]
    fn a_walk_past_its_step_cap_gives_none() {
        let p = Pattern::parse("[a-z]+").unwrap();
        assert_eq!(p.walk(10_000, 100, &mut Lcg(1)), None);
    }

    /// Draws that always answer the same: `below(n)` is `pick.min(n - 1)`.
    struct Fixed {
        pick: u64,
        scalar: char,
    }

    impl Draws for Fixed {
        fn below(&mut self, n: u64) -> u64 {
            self.pick.min(n - 1)
        }
        fn scalar(&mut self) -> char {
            self.scalar
        }
    }

    #[test]
    fn a_negated_class_no_draw_meets_falls_back_to_a_scan() {
        // Every draw is printable ASCII, which `[^ -~]` refuses.
        let p = Pattern::parse("[^ -~]+").unwrap();
        let mut d = Fixed {
            pick: 0,
            scalar: 'b',
        };
        assert_eq!(p.walk(2, 4_096, &mut d).as_deref(), Some("\0\0"));
        // A draw the class takes is kept.
        let mut d = Fixed {
            pick: 0,
            scalar: 'é',
        };
        assert_eq!(p.walk(1, 4_096, &mut d).as_deref(), Some("é"));
    }

    #[test]
    fn a_member_drawn_among_the_surrogates_is_the_range_start() {
        let p = Pattern::parse("[\u{D7FF}-\u{E000}]").unwrap();
        let mut d = Fixed {
            pick: 1,
            scalar: 'b',
        };
        assert_eq!(p.walk(1, 4_096, &mut d).as_deref(), Some("\u{D7FF}"));
        let mut d = Fixed {
            pick: 0x801,
            scalar: 'b',
        };
        assert_eq!(p.walk(1, 4_096, &mut d).as_deref(), Some("\u{E000}"));
    }

    #[test]
    fn distances_count_the_scalars_left_to_read() {
        let p = Pattern::parse("ab|c").unwrap();
        assert_eq!(p.to_match.first(), Some(&1));
        assert_eq!(p.to_match.last(), Some(&0));
    }

    /// Whole-text match over an [`Nfa`] by sets of states, independent of
    /// [`Pattern::run`].
    fn nfa_matches(n: &Nfa, text: &str) -> bool {
        let close = |start: Vec<usize>| {
            let mut out = std::collections::BTreeSet::new();
            let mut work = start;
            while let Some(pc) = work.pop() {
                if !out.insert(pc) {
                    continue;
                }
                let at = |o: i32| pc.checked_add_signed(o as isize);
                match n.insts.get(pc) {
                    Some(NfaInst::Split(a, b)) => work.extend(at(*a).into_iter().chain(at(*b))),
                    Some(NfaInst::Jmp(a)) => work.extend(at(*a)),
                    _ => {}
                }
            }
            out
        };
        let mut now = close(vec![0]);
        for c in text.chars() {
            let next = now
                .iter()
                .filter(|&&pc| match n.insts.get(pc) {
                    Some(NfaInst::Char(x)) => *x == c,
                    Some(NfaInst::Any) => true,
                    Some(NfaInst::Class(k)) => n.classes.get(*k as usize).is_some_and(|k| {
                        k.ranges.iter().any(|&(lo, hi)| lo <= c && c <= hi) != k.negated
                    }),
                    _ => false,
                })
                .map(|pc| pc + 1)
                .collect();
            now = close(next);
        }
        now.iter()
            .any(|&pc| matches!(n.insts.get(pc), Some(NfaInst::Match)))
    }

    #[test]
    fn the_copied_nfa_matches_what_the_pattern_matches() {
        let cases = [
            ("A-[0-9]{3}", ["A-100", "A-1000", "a-100", ""]),
            ("cats?|dogs?", ["cat", "dogs", "cow", "catss"]),
            ("[^ ]*", ["ab", "a b", "", " "]),
            ("[a-f0-9]{2,4}", ["0f", "deadb", "a", "dead"]),
            ("a.c", ["aβc", "abbc", "ac", "abc"]),
            ("(a|aa)*b", ["aaab", "aaa", "b", "ab"]),
        ];
        for (p, texts) in cases {
            let pat = Pattern::parse(p).unwrap();
            let nfa = pat.nfa();
            for t in texts {
                assert_eq!(nfa_matches(&nfa, t), pat.is_match(t), "{p} on {t:?}");
            }
        }
        let n = Pattern::parse("[^a-c]").unwrap().nfa();
        assert_eq!(
            n.classes,
            vec![NfaClass {
                negated: true,
                ranges: vec![('a', 'c')]
            }]
        );
        assert_eq!(n.insts, vec![NfaInst::Class(0), NfaInst::Match]);
    }
}
