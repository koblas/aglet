//! Writes a generated program as AGL source: the variables in scope, and
//! the expressions and statements made from them. Whatever operations are
//! given, the text must check: a variable is only read where it is in scope,
//! only written where it is the block's own, and used at least once. What a
//! block changes and does not read is read at its end: a change that nothing
//! reads is an error (DOC-SPEC 7). This does not ask the checker what those
//! are, so a program that it refuses fails the suite.

use crate::ops::{Op, Program};
use crate::rng::Rng;
use crate::table;
use crate::ty::{Binds, DEPTH, Need, Ty, random};
use std::mem::{replace, take};

/// What a function, a closure or a task's body allows.
#[derive(Clone)]
pub struct Frame {
    /// The `Io` in reach. A body that has one returns a `Result`.
    pub io: Option<String>,
    /// What it returns, inside the `Result` if it has an `Io`.
    pub ret: Ty,
    /// Whether an `Err` that leaves it is met by its caller.
    pub fails: bool,
    /// Whether a trap in it is met by an `io.isolate`.
    pub traps: bool,
    loops: Vec<Loop>,
    /// The `match` blocks open in the innermost loop.
    matches: usize,
}

#[derive(Clone)]
struct Loop {
    label: String,
    /// Whether it may end before what it walks does.
    breaks: bool,
    named: bool,
    matches: usize,
}

struct Var {
    name: String,
    ty: Ty,
    /// Declared with `var`, or a `mut` parameter.
    mutable: bool,
    used: bool,
    /// Not yet given its last use.
    live: bool,
    /// The index of its frame; a constant has none.
    frame: Option<usize>,
}

/// A variable or a field of one.
pub struct Place {
    pub path: String,
    pub ty: Ty,
    root: usize,
    mutable: bool,
}

/// The variables that a block changed, by index.
#[derive(Default)]
struct Changed {
    /// By the operation being written: its own operands do not read them.
    now: Vec<usize>,
    /// Before that, and not read since.
    unread: Vec<usize>,
}

/// A function of the program, as its callers see it.
#[derive(Clone)]
pub struct Sig {
    pub name: String,
    /// Each with whether it is `mut`.
    pub params: Vec<(bool, Ty)>,
    pub ret: Ty,
    pub cost: usize,
}

/// The set of errors every body with an `Io` returns.
pub const ERRORS: &str = "Stop | Cancelled";

/// Returns `Stop` for an `n` that no run has: a body may hold nothing else that
/// fails, and a declared error is one that the body returns.
pub const STOPS: &str = "if n == -7 {\nreturn Err(Stop([\"far\"]))\n}\n";

/// The most statements one call may run, its loops counted.
const COST: usize = 600;

pub struct Render<'p> {
    pub rng: Rng,
    pub out: String,
    pub frames: Vec<Frame>,
    pub sigs: Vec<Sig>,
    vars: Vec<Var>,
    names: usize,
    /// The roots the call being written passes as `mut`, and by read.
    written: Vec<usize>,
    read: Vec<usize>,
    /// For each open block, the innermost last.
    changed: Vec<Changed>,
    /// How many reads were added for a change.
    reads: usize,
    /// The operations for the next closure built.
    pub body: Option<&'p [Op]>,
    /// How often the statement being written runs, and what all did so far.
    pub times: usize,
    cost: usize,
}

/// The source of `program`, in canonical form if it parses.
pub fn source(program: &Program) -> String {
    let mut r = Render {
        rng: Rng::new(0),
        out: String::new(),
        frames: Vec::new(),
        sigs: Vec::new(),
        vars: Vec::new(),
        names: 0,
        written: Vec::new(),
        read: Vec::new(),
        changed: Vec::new(),
        reads: 0,
        body: None,
        times: 1,
        cost: 0,
    };
    for (name, ty) in table::CONSTANTS {
        r.vars.push(Var {
            name: (*name).to_string(),
            ty: Ty::of(ty),
            mutable: false,
            used: true,
            live: true,
            frame: None,
        });
    }
    let (fns, main): (Vec<&Op>, Vec<&Op>) = program.ops.iter().partition(|op| op.kind.top);
    for op in fns {
        r.op(op);
    }
    let frame = Frame::new(Some("io".into()), Ty::of("()"));
    let text = r.framed(frame, |r| {
        for op in main {
            r.op(op);
        }
        r.show("end");
    });
    r.out.push_str(&format!(
        "\nfn run(io: Io, n: Int) -> Result<(), {ERRORS}> {{\n{STOPS}{text}return Ok(())\n}}\n{}",
        table::MAIN
    ));
    let text = table::with_declarations(&r.out);
    // What does not parse fails when it is checked.
    agl_syntax::fmt::format(&text).unwrap_or(text)
}

impl Frame {
    pub fn new(io: Option<String>, ret: Ty) -> Frame {
        Frame {
            io,
            ret,
            fails: false,
            traps: false,
            loops: Vec::new(),
            matches: 0,
        }
    }
}

impl<'p> Render<'p> {
    pub fn op(&mut self, op: &'p Op) {
        if op.kind.io && self.io().is_none() {
            return;
        }
        let rng = replace(&mut self.rng, Rng::new(op.entropy));
        let calls = (take(&mut self.written), take(&mut self.read));
        self.cost += self.times;
        (op.kind.render)(self, op);
        self.written_out();
        (self.written, self.read) = calls;
        self.rng = rng;
    }

    pub fn ops(&mut self, ops: &'p [Op]) {
        for op in ops {
            self.op(op);
        }
    }

    pub fn line(&mut self, text: &str) {
        self.out.push_str(text);
        self.out.push('\n');
    }

    pub fn frame(&self) -> &Frame {
        self.frames.last().expect("in a function")
    }

    pub fn io(&self) -> Option<String> {
        self.frames.last()?.io.clone()
    }

    /// The `Io` of an operation that asks for one.
    pub fn my_io(&self) -> String {
        self.io().expect("the operation needs an `Io`")
    }

    pub fn fresh(&mut self, prefix: &str) -> String {
        self.names += 1;
        format!("{prefix}{}", self.names)
    }

    /// The text of what `body` writes, as a block of its own.
    pub fn block(&mut self, body: impl FnOnce(&mut Self)) -> String {
        let out = take(&mut self.out);
        let calls = (take(&mut self.written), take(&mut self.read));
        let scope = self.vars.len();
        self.changed.push(Changed::default());
        body(self);
        self.settle(scope);
        self.changed.pop();
        self.vars.truncate(scope);
        (self.written, self.read) = calls;
        replace(&mut self.out, out)
    }

    /// A new value, that no call being written passes.
    pub fn fresh_value(&mut self, ty: &Ty) -> String {
        let calls = (take(&mut self.written), take(&mut self.read));
        let value = self.build(ty, 1);
        (self.written, self.read) = calls;
        value
    }

    /// The same, as the body of a function or a closure.
    pub fn framed(&mut self, frame: Frame, body: impl FnOnce(&mut Self)) -> String {
        self.frames.push(frame);
        let text = self.block(body);
        self.frames.pop();
        text
    }

    /// The same, as an arm of a `match`.
    pub fn arm(&mut self, body: impl FnOnce(&mut Self)) -> String {
        self.frames.last_mut().expect("in a function").matches += 1;
        let text = self.block(body);
        self.frames.last_mut().expect("in a function").matches -= 1;
        text
    }

    /// The loop `header` whose body `body` writes, which runs `times` times
    /// at most, after the label it needs. Only if it `breaks` may an
    /// operation in it end it.
    pub fn looped(
        &mut self,
        header: &str,
        times: usize,
        breaks: bool,
        body: impl FnOnce(&mut Self),
    ) {
        let label = self.fresh("loop");
        let frame = self.frames.last_mut().expect("in a function");
        let matches = frame.matches;
        frame.loops.push(Loop {
            label: label.clone(),
            breaks,
            named: false,
            matches,
        });
        self.times *= times;
        let text = self.block(body);
        self.times /= times;
        let frame = self.frames.last_mut().expect("in a function");
        let named = frame.loops.pop().is_some_and(|l| l.named);
        let label = if named {
            format!("{label}: ")
        } else {
            String::new()
        };
        self.line(&format!("{label}{header} {{\n{text}}}"));
    }

    /// `word`, a `break` or a `continue`, with the label it needs.
    fn jump(&mut self, word: &str) -> String {
        let frame = self.frames.last_mut().expect("in a function");
        let matches = frame.matches;
        let at = frame.loops.last_mut().expect("in a loop");
        if at.matches == matches {
            return word.to_string();
        }
        at.named = true;
        format!("{word} {}", at.label)
    }

    /// A statement that leaves the block early, if one may here.
    pub fn leave(&mut self) -> Option<String> {
        let (io, fails, traps) = {
            let frame = self.frame();
            (frame.io.is_some(), frame.fails, frame.traps)
        };
        let mut ways = Vec::new();
        if let Some(at) = self.frame().loops.last() {
            ways.push("continue");
            if at.breaks {
                ways.push("break");
            }
        }
        if fails {
            ways.push("err");
        }
        if fails || !io {
            ways.push("return");
        }
        if traps {
            ways.push("trap");
        }
        let way = *self.rng.pick(&ways)?;
        Some(match way {
            "err" => format!("return Err(Stop([f\"stop {{n}}\", \"at {}\"]))", self.names),
            "trap" => "assert false, \"planned\"".into(),
            "return" => {
                let ret = self.frame().ret.clone();
                let value = self.fresh_value(&ret);
                if io {
                    format!("return Ok({value})")
                } else {
                    format!("return {value}")
                }
            }
            _ => self.jump(way),
        })
    }

    /// Stops the loop this begins after its fourth pass.
    pub fn stops_after(&mut self, count: &str) {
        self.line(&format!(
            "{count} = {count} + 1\nif {count} > 4 {{\nbreak\n}}"
        ));
    }

    /// Lets the rest of the statement read what it also writes.
    pub fn may_read(&mut self, place: &Place) {
        self.written.retain(|root| *root != place.root);
    }

    /// Whether what runs here runs once a call.
    pub fn once(&self) -> bool {
        self.times == 1
    }

    /// Whether calling something that costs `cost` here is still cheap.
    pub fn affords(&mut self, cost: usize) -> bool {
        let fits = self.cost + self.times * cost <= COST;
        if fits {
            self.cost += self.times * cost;
        }
        fits
    }

    /// The cost of what was written since the last call of this.
    pub fn take_cost(&mut self) -> usize {
        take(&mut self.cost)
    }

    /// Uses each variable from `scope` on that nothing used yet, and reads
    /// what this block changed and did not read: every other one on one path
    /// only, so that the changed value ends unread on the other.
    pub fn settle(&mut self, scope: usize) {
        let mut lines = String::new();
        for v in self.vars.iter_mut().skip(scope).filter(|v| !v.used) {
            v.used = true;
            lines.push_str(&format!("let _ = {}\n", v.name));
        }
        self.written_out();
        let unread = self.changed.last_mut().map(|c| take(&mut c.unread));
        for at in unread.into_iter().flatten() {
            let v = self.vars.get(at).expect("in scope while its block is open");
            let read = format!("let _ = reads({})", v.name);
            self.reads += 1;
            lines.push_str(&match self.reads % 2 {
                0 => format!("if n == 2 {{\n{read}\n}}\n"),
                _ => format!("{read}\n"),
            });
        }
        self.out.push_str(&lines);
    }

    /// The statements that change what this block has changed so far are
    /// written: what comes next may read it.
    fn written_out(&mut self) {
        if let Some(c) = self.changed.last_mut() {
            c.unread.append(&mut c.now);
            c.unread.sort_unstable();
            c.unread.dedup();
        }
    }

    /// The text reads variable `v`, on some path from all that is written
    /// before it.
    fn reads(&mut self, v: usize) {
        for c in &mut self.changed {
            c.unread.retain(|&k| k != v);
        }
    }

    /// The last line written changes the variable that `path` starts from.
    pub fn changes(&mut self, path: &str) {
        let name = path.split('.').next();
        let mut named = self.vars.iter_mut().enumerate().rev();
        let (at, v) = named
            .find(|(_, v)| Some(&*v.name) == name)
            .expect("a variable in scope");
        v.used = true;
        if let Some(c) = self.changed.last_mut() {
            c.now.push(at);
        }
        self.written_out();
    }

    /// Ends a function's or a closure's body with its result.
    pub fn returns(&mut self, scope: usize) {
        let frame = self.frame().clone();
        let value = self.expr(&frame.ret);
        self.settle(scope);
        self.line(&match frame.io {
            Some(_) => format!("return Ok({value})"),
            None => format!("return {value}"),
        });
    }

    /// The place in the list of variables where a new scope begins.
    pub fn scope(&self) -> usize {
        self.vars.len()
    }

    /// Adds a variable that the text already declares.
    pub fn declare(&mut self, name: &str, ty: &Ty, mutable: bool) {
        self.vars.push(Var {
            name: name.to_string(),
            ty: ty.clone(),
            mutable,
            used: false,
            live: true,
            frame: self.frames.len().checked_sub(1),
        });
    }

    /// Declares a variable of type `ty` that holds `value`.
    pub fn bind(&mut self, ty: &Ty, value: &str, mutable: bool) -> String {
        let name = self.fresh(prefix(ty));
        let word = if mutable { "var" } else { "let" };
        self.line(&format!("{word} {name}: {} = {value}", ty.text()));
        self.declare(&name, ty, mutable);
        name
    }

    /// Prints `#tag` and every variable of this body that is not retired, or
    /// what can be of one that has no `string.debug`: a
    /// write that shows through another name changes a line.
    pub fn show(&mut self, tag: &str) {
        let Some(io) = self.io() else { return };
        let here = self.frames.len().checked_sub(1);
        let mut text = String::new();
        let mut shown = Vec::new();
        for (at, v) in self.vars.iter_mut().enumerate() {
            if !v.live || v.frame != here {
                continue;
            }
            if !v.ty.args.iter().all(Ty::is_data) {
                if let Some(part) = table::partly(&v.ty, &v.name) {
                    text.push_str(&format!(" {}~{{string.debug({part})}}", v.name));
                    v.used = true;
                    shown.push(at);
                }
                continue;
            }
            let (whole, walk) = (v.ty.is_data(), table::walk(v.ty.head));
            if whole {
                text.push_str(&format!(" {}={{string.debug({})}}", v.name, v.name));
            }
            if let Some(walk) = walk {
                text.push_str(&format!(" {}{{string.debug({}{walk})}}", v.name, v.name));
            }
            if whole || walk.is_some() {
                v.used = true;
                shown.push(at);
            }
        }
        self.written_out();
        for v in shown {
            self.reads(v);
        }
        self.print(&io, &format!("#{tag}{text}"));
    }

    /// Prints `#tag` and the value `path` alone.
    pub fn tell(&mut self, tag: &str, path: &str) {
        if let Some(io) = self.io() {
            for v in self.vars.iter_mut().filter(|v| v.name == path) {
                v.used = true;
            }
            self.print(&io, &format!("#{tag} {{string.debug({path})}}"));
        }
    }

    /// Prints the line `text`, whose braces hold expressions.
    pub fn print(&mut self, io: &str, text: &str) {
        let mark = if text.contains('{') { "f" } else { "" };
        self.line(&format!("{io}.console.print({mark}\"{text}\")?"));
    }

    /// Every variable in reach, and every field of one.
    fn places(&self) -> Vec<Place> {
        let here = self.frames.len().checked_sub(1);
        let mut places = Vec::new();
        for (root, v) in self.vars.iter().enumerate().filter(|(_, v)| v.live) {
            let mut todo = vec![(v.name.clone(), v.ty.clone(), 0)];
            while let Some((path, ty, deep)) = todo.pop() {
                if deep < 3 {
                    for (field, inner) in table::fields(&ty) {
                        todo.push((format!("{path}.{field}"), inner, deep + 1));
                    }
                }
                places.push(Place {
                    path,
                    ty,
                    root,
                    mutable: v.mutable && v.frame == here,
                });
            }
        }
        places
    }

    /// A place that has the shape `want`, whose letters are then bound: one
    /// that may be written, or one to read. `None` when there is none.
    pub fn place(&mut self, want: &Ty, binds: &mut Binds, write: bool) -> Option<Place> {
        let barred = if write {
            [self.written.clone(), self.read.clone()].concat()
        } else {
            self.written.clone()
        };
        let mut found = self.places();
        found.retain(|p| {
            (p.mutable || !write)
                && !barred.contains(&p.root)
                && want.matches(&p.ty, &mut binds.clone())
        });
        let at = (!found.is_empty()).then(|| self.rng.below(found.len()))?;
        let place = found.swap_remove(at);
        want.matches(&place.ty, binds);
        if write {
            self.written.push(place.root);
        } else {
            self.read.push(place.root);
        }
        self.uses(&place, write);
        Some(place)
    }

    /// The operation being written changes `place`, or else reads it.
    fn uses(&mut self, place: &Place, write: bool) {
        if let Some(v) = self.vars.get_mut(place.root) {
            v.used = true;
        }
        if !write {
            self.reads(place.root);
        } else if let Some(c) = self.changed.last_mut() {
            c.now.push(place.root);
        }
    }

    /// Makes this use of `place` its variable's last.
    pub fn retire(&mut self, place: &Place) {
        if let Some(v) = self.vars.get_mut(place.root) {
            v.live = v.frame.is_none();
        }
    }

    /// As [`Render::place`], a new variable if there is none.
    pub fn place_or_new(&mut self, want: &Ty, binds: &mut Binds, write: bool) -> Place {
        if let Some(place) = self.place(want, binds, write) {
            return place;
        }
        let ty = want.filled(&mut self.rng, binds, DEPTH);
        // Its value is no argument of the call that needs it.
        let calls = (take(&mut self.written), take(&mut self.read));
        let value = self.expr(&ty);
        (self.written, self.read) = calls;
        let path = self.bind(&ty, &value, write);
        let root = self.vars.len() - 1;
        if write {
            self.written.push(root);
        } else {
            self.read.push(root);
        }
        let place = Place {
            path,
            ty,
            root,
            mutable: write,
        };
        self.uses(&place, write);
        place
    }

    /// A type to declare something with.
    pub fn any_type(&mut self) -> Ty {
        random(&mut self.rng, Need::Any, DEPTH)
    }

    /// A value of type `ty`: a place, which may be its variable's last use,
    /// a part of one, or something new.
    pub fn expr(&mut self, ty: &Ty) -> String {
        self.expr_at(ty, 0)
    }

    fn expr_at(&mut self, ty: &Ty, deep: usize) -> String {
        // A loop that put a recursive value in itself would double it each
        // time.
        if self.times > 1 && table::recursive(ty) {
            return self.build(ty, deep);
        }
        let value = match self.rng.below(10) {
            0..=4 => self.taken(ty),
            5 => self.part(ty),
            _ => None,
        };
        let value = value.unwrap_or_else(|| self.build(ty, deep));
        if !self.rng.chance(1, 20) {
            return value;
        }
        // It may leave while what was built before it is still held.
        let k = 2 + self.rng.below(3);
        let frame = self.frame();
        match (frame.traps, frame.fails) {
            (true, _) => format!("traps<{}>({value}, when: n == {k})", ty.text()),
            (_, true) => format!("risky<{}>({value}, fail: n == {k})?", ty.text()),
            _ => value,
        }
    }

    /// A place of type `ty`, one time in four its variable's last use.
    fn taken(&mut self, ty: &Ty) -> Option<String> {
        let place = self.place(ty, &mut Binds::default(), false)?;
        if self.rng.chance(1, 4) {
            self.retire(&place);
        }
        Some(place.path)
    }

    /// A value of type `ty` out of something that holds it.
    fn part(&mut self, ty: &Ty) -> Option<String> {
        let &(holder, text) = self.rng.pick(table::PARTS)?;
        let mut binds = Binds::default();
        if !Ty::of("T").matches(ty, &mut binds) {
            return None;
        }
        // Read before the call, so it may be of what the call writes.
        let calls = (take(&mut self.written), take(&mut self.read));
        let place = self.place(&Ty::of(holder), &mut binds, false);
        (self.written, self.read) = calls;
        let path = place?.path;
        Some(path + &self.fill(text, &mut binds))
    }

    /// `text` with each `{...}` replaced: `{i}`, `{nat}` and `{pos}` by a
    /// number; `{mut T}` by a place to write, marked `mut` unless it is what
    /// the text begins with; `{var T}` by a place to read; `{new T}` by a
    /// new value; `{few T}` by a list of a few; `{T}` by any value of the
    /// type, and `{let T}` by a variable that holds it. A letter is one type
    /// all through.
    pub fn fill(&mut self, text: &'static str, binds: &mut Binds) -> String {
        let mut out = String::new();
        let mut rest = text;
        while let Some((before, after)) = rest.split_once('{') {
            let (hole, after) = after.split_once('}').expect("a closed `{`");
            out.push_str(before);
            let (word, ty) = match hole.split_once(' ') {
                Some((word @ ("mut" | "var" | "new" | "few" | "let"), ty)) => (word, ty),
                _ => ("", hole),
            };
            let value = match (word, ty) {
                ("", "i") => self.index(),
                ("", "nat") => self.rng.below(4).to_string(),
                ("", "pos") => (1 + self.rng.below(3)).to_string(),
                ("mut", _) => {
                    let mark = if out.is_empty() { "" } else { "mut " };
                    let place = self.place_or_new(&Ty::of(ty), binds, true);
                    format!("{mark}{}", place.path)
                }
                ("var", _) => self.place_or_new(&Ty::of(ty), binds, false).path,
                _ => {
                    let ty = Ty::of(ty).filled(&mut self.rng, binds, 1);
                    match word {
                        "new" => self.build(&ty, 2),
                        "few" => self.few(&ty),
                        "let" => {
                            let value = self.expr_at(&ty, 1);
                            let name = self.bind(&ty, &value, false);
                            self.vars.last_mut().expect("just bound").used = true;
                            name
                        }
                        _ => self.expr_at(&ty, 1),
                    }
                }
            };
            out.push_str(&value);
            rest = after;
        }
        out + rest
    }

    /// A list of type `ty`, at most four items of it if it is a place, so
    /// that a loop that adds it does not double what is there.
    fn few(&mut self, ty: &Ty) -> String {
        let calls = (take(&mut self.written), take(&mut self.read));
        let place = self.taken(ty);
        (self.written, self.read) = calls;
        match place {
            Some(path) => format!("{path}.slice(from: 0, to: 4)"),
            None => self.build(ty, 1),
        }
    }

    fn index(&mut self) -> String {
        let near = ["0", "1", "2", "3", "n", "n + 1", "-1"];
        (*self.rng.pick(&near).expect("some")).to_string()
    }

    /// A new value of type `ty`, `deep` levels inside another. What is in
    /// it may be a place.
    pub fn build(&mut self, ty: &Ty, deep: usize) -> String {
        let k = self.rng.below(6);
        let many = self.rng.below(4_usize.saturating_sub(deep).max(2));
        match (ty.head, ty.args.as_slice()) {
            ("Int", _) => match self.rng.below(4) {
                0 => k.to_string(),
                _ => format!("n + {k}"),
            },
            ("Natural", _) => k.to_string(),
            ("Bool", _) => self.condition(),
            ("Char", _) => match self.rng.below(4) {
                0 => format!("Char.of(n + {k}).or('?')"),
                // Of 1 to 4 bytes.
                1 => format!("Char.of(0x7E + n * {k} * 0x700).or('𝄞')"),
                _ => format!(
                    "'{}'",
                    ["a", "b", "\\n", "é", "日", "𝄞"].get(k).expect("six")
                ),
            },
            ("String", _) => self.string(k),
            ("Bytes", _) => match self.rng.below(5) {
                0 => format!("Bytes.zeroed({k})"),
                1 => format!("f\"view {{n + {k}}} of bytes\".to_bytes().slice(from: {k}, to: 9)"),
                _ => format!("f\"bytes {{n + {k}}}\".to_bytes()"),
            },
            ("List", [item]) => format!("[{}]", self.exprs(item, many, deep)),
            ("Option", _) if deep > 2 && table::recursive(ty) => "None".into(),
            ("Option", [item]) => match self.rng.below(4) {
                0 => "None".into(),
                _ => format!("Some({})", self.expr_at(item, deep + 1)),
            },
            ("()", items) => {
                let items: Vec<String> = items.iter().map(|t| self.expr_at(t, deep + 1)).collect();
                format!("({})", items.join(", "))
            }
            ("fn", args) => {
                let (ret, params) = args.split_last().expect("a result");
                self.closure(params, ret)
            }
            ("Map", [_, _]) => format!("Map.from([{}])", self.pairs(&ty.args, many, deep)),
            ("Set", [item]) => format!("Set.from([{}])", self.exprs(item, many, deep)),
            ("SortedMap", [_, _]) => {
                let pairs = self.pairs(&ty.args, many, deep);
                format!("collections.SortedMap.from([{pairs}])")
            }
            ("SortedSet" | "Deque" | "Heap", [item]) => {
                let items = self.exprs(item, many, deep);
                format!("collections.{}.from([{items}])", ty.head)
            }
            ("Lru", [key, value]) => {
                let pairs = self.pairs(&ty.args, many, deep);
                format!("lru_of<{}, {}>([{pairs}])", key.text(), value.text())
            }
            ("Slots", [item]) => {
                format!(
                    "slots_of<{}>([{}])",
                    item.text(),
                    self.exprs(item, many, deep)
                )
            }
            ("Id", [item]) => format!("id_of<{}>({})", item.text(), self.expr_at(item, deep + 1)),
            ("Seq", [item]) => {
                format!(
                    "seq_of<{}>([{}])",
                    item.text(),
                    self.exprs(item, many, deep)
                )
            }
            _ => self.made(ty, deep),
        }
    }

    /// A new value of one of the program's own types: from its fields, or a
    /// record with one field of another's changed.
    fn made(&mut self, ty: &Ty, deep: usize) -> String {
        let mut makes = table::makes(ty);
        assert!(!makes.is_empty(), "no value of type {}", ty.text());
        if makes.len() == 1 && self.times == 1 && self.rng.chance(1, 4) {
            let base = self.place(ty, &mut Binds::default(), false);
            let field = self.rng.pick(&table::fields(ty)).cloned();
            if let (Some(base), Some((field, inner))) = (base, field) {
                let value = self.expr_at(&inner, deep + 1);
                return format!("{}({field}: {value}, ..{})", ty.head, base.path);
            }
        }
        // The first of several holds nothing.
        let at = if deep > 2 {
            0
        } else {
            self.rng.below(makes.len())
        };
        let (name, fields) = makes.swap_remove(at);
        let mut values = Vec::new();
        for (field, inner) in &fields {
            let value = self.expr_at(inner, deep + 1);
            values.push(match fields.len() {
                1 => value,
                _ => format!("{field}: {value}"),
            });
        }
        match values.len() {
            0 => name.to_string(),
            _ => format!("{name}({})", values.join(", ")),
        }
    }

    fn pairs(&mut self, types: &[Ty], many: usize, deep: usize) -> String {
        self.exprs(&Ty::new("()", types.to_vec()), many, deep)
    }

    pub fn exprs(&mut self, ty: &Ty, many: usize, deep: usize) -> String {
        let items: Vec<String> = (0..many).map(|_| self.expr_at(ty, deep + 1)).collect();
        items.join(", ")
    }

    fn string(&mut self, k: usize) -> String {
        match self.rng.below(6) {
            0 => format!("\"s{k}\""),
            1 => format!("f\"a text of some length {{n + {k}}}\""),
            2 => format!("f\"view {{n + {k}}} of a text\".slice(from: {k}, to: 9)"),
            3 => match self.taken(&Ty::of("String")) {
                Some(path) => {
                    let part = self.bind(
                        &Ty::of("String"),
                        &format!("{path}.slice(from: 0, to: 20)"),
                        false,
                    );
                    format!("f\"{{{part}}}{k}\"")
                }
                None => format!("\"t{k}\""),
            },
            _ => format!("f\"s{{n + {k}}}\""),
        }
    }

    pub fn condition(&mut self) -> String {
        let k = self.rng.below(5);
        match self.rng.below(6) {
            0 => format!("n == {k}"),
            1 => format!("n > {k}"),
            2 => match self.place(&Ty::of("List<T>"), &mut Binds::default(), false) {
                Some(p) => format!("{}.len() > {k}", p.path),
                None => format!("n < {k}"),
            },
            _ => {
                let mut binds = Binds::default();
                let Some(a) = self.place(&Ty::of("D"), &mut binds, false) else {
                    return format!("n != {k}");
                };
                if a.ty.head == "Bool" {
                    // Comparisons do not chain.
                    return a.path;
                }
                let b = self.place(&a.ty, &mut Binds::default(), false);
                let b = match b {
                    Some(b) if b.path != a.path => b.path,
                    _ => self.fresh_value(&a.ty),
                };
                format!("{} == {b}", a.path)
            }
        }
    }

    /// A closure, whose body runs the operations set aside for it.
    pub fn closure(&mut self, params: &[Ty], ret: &Ty) -> String {
        let ops = self.body.take().unwrap_or_default();
        let names: Vec<String> = params.iter().map(|_| self.fresh("p")).collect();
        // Run once for each item, by whatever is given it.
        self.times *= 4;
        let mut frame = Frame::new(None, ret.clone());
        frame.traps = self.frames.last().is_some_and(|f| f.traps);
        let text = self.framed(frame, |r| {
            let scope = r.scope();
            for (name, ty) in names.iter().zip(params) {
                r.declare(name, ty, false);
            }
            r.ops(ops);
            r.returns(scope);
        });
        self.times /= 4;
        let params: Vec<String> = names
            .iter()
            .zip(params)
            .map(|(name, ty)| format!("{name}: {}", ty.text()))
            .collect();
        format!("fn({}) -> {} {{\n{text}}}", params.join(", "), ret.text())
    }
}

/// How the name of a variable of type `ty` begins.
fn prefix(ty: &Ty) -> &'static str {
    match ty.head {
        "Int" | "Natural" => "i",
        "String" => "s",
        "Char" => "c",
        "List" => "xs",
        "()" => "pair",
        "Option" => "maybe",
        "fn" => "f",
        "Map" | "SortedMap" | "Lru" => "map",
        "Set" | "SortedSet" => "set",
        "Seq" => "seq",
        _ => "v",
    }
}
