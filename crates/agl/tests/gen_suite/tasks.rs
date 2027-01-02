//! The operations that take values from one task to another (DOC-SPEC 10
//! "Sharing between tasks", 11). Both sides read and write the storage they
//! share, with switch points in between, before the one waits for the
//! other: a `join` at once would order everything.
//!
//! None can deadlock: a send that may wait has a receiver that takes all or
//! goes, or a deadline, and the body of a `with` takes no other lock.

use crate::ops::Op;
use crate::render::{ERRORS, Frame, Place, Render};
use crate::table;
use crate::ty::{Binds, DEPTH, Need, Ty, random};

/// What is written `match <head>fn(<name>) -> Result<ret, ..> { body }) { .. }`:
/// `arms` are the ways it ends that are not a `Result`'s, and `ok`
/// and `err` the patterns of those that are. In the body the `Io` is
/// `name` followed by `field`.
struct Scope<'a> {
    head: String,
    field: &'a str,
    ok: &'a str,
    err: &'a str,
    arms: String,
    traps: bool,
}

/// Renders `scope`, whose body returns a value of a type drawn here.
fn scoped<'p>(r: &mut Render<'p>, tag: &str, scope: &Scope, body: impl FnOnce(&mut Render<'p>)) {
    let (io, name, ret) = (r.my_io(), r.fresh("t"), r.any_type());
    let mut frame = Frame::new(Some(format!("{name}{}", scope.field)), ret.clone());
    (frame.fails, frame.traps) = (true, scope.traps || r.frame().traps);
    let text = r.framed(frame, |r| {
        let at = r.scope();
        body(r);
        r.show(tag);
        r.returns(at);
    });
    let got = r.fresh("got");
    let kept = r.arm(|r| {
        r.declare(&got, &ret, false);
        r.show("kept");
    });
    let ok = scope.ok.replace('_', &got);
    r.line(&format!(
        "match {}fn({name}) -> Result<{}, {ERRORS}> {{\n{text}}}) {{\n{ok} => {{\n{kept}}},\n{} => {io}.console.print(f\"#err {{string.debug(e)}}\")?,\n{}}}",
        scope.head,
        ret.text(),
        scope.err,
        scope.arms,
    ));
    r.show(&format!("{tag}:after"));
}

/// A body whose trap or `Err` is met here: what it held is released.
pub fn isolate<'p>(r: &mut Render<'p>, op: &'p Op) {
    let io = r.my_io();
    let scope = Scope {
        head: format!("{io}.isolate("),
        field: "",
        ok: "Ok(Ok(_))",
        err: "Ok(Err(e))",
        arms: format!("Err(trap) => {io}.console.print(f\"#trap {{trap.message}}\")?,\n"),
        traps: true,
    };
    scoped(r, "isolate", &scope, |r| r.ops(&op.body));
}

/// A body with a deadline, which may discard what it made.
fn limited<'p>(r: &mut Render<'p>, tag: &str, body: impl FnOnce(&mut Render<'p>)) {
    let io = r.my_io();
    let limit = 1 + r.rng.below(4);
    let scope = Scope {
        head: format!("{io}.within(time.ms({limit}), "),
        field: "",
        ok: "Finished(Ok(_))",
        err: "Finished(Err(e))",
        arms: format!("TimedOut => {io}.console.print(\"#late\")?,\n"),
        traps: false,
    };
    scoped(r, tag, &scope, body);
}

pub fn within<'p>(r: &mut Render<'p>, op: &'p Op) {
    limited(r, "within", |r| {
        r.ops(&op.body);
        pause(r);
    });
}

/// A send that waits until its deadline: its message comes back. The channel
/// is full before the deadline starts, so that the receive after it finds a
/// message however soon the deadline passes.
pub fn waits<'p>(r: &mut Render<'p>, _: &'p Op) {
    let ty = message(r);
    let (tx, rx) = channel(r, &ty, 1);
    let value = r.expr(&ty);
    let value = r.bind(&ty, &value, false);
    send(r, &tx, &value);
    limited(r, "waits", |r| send(r, &tx, &value));
    let io = r.my_io();
    let maybe = Ty::new("Option", vec![ty]);
    r.bind(&maybe, &format!("{rx}.recv({io})?"), false);
    r.show("received");
}

fn group<'p>(r: &mut Render<'p>, tag: &str, body: impl FnOnce(&mut Render<'p>)) {
    let scope = Scope {
        head: format!("{}.group(", r.my_io()),
        field: ".io",
        ok: "Ok(_)",
        err: "Err(e)",
        arms: String::new(),
        traps: false,
    };
    scoped(r, tag, &scope, body);
}

/// Starts a task that returns a value of type `ret`: its name. What `body`
/// writes is the task's, which returns early only if it `fails`: one that
/// others send to must not.
fn spawn<'p>(
    r: &mut Render<'p>,
    ret: &Ty,
    fails: bool,
    body: impl FnOnce(&mut Render<'p>),
) -> String {
    let group = r.my_io();
    let (task, t) = (r.fresh("task"), r.fresh("t"));
    let mut frame = Frame::new(Some(t.clone()), ret.clone());
    (frame.fails, frame.traps) = (fails, r.frame().traps);
    let text = r.framed(frame, |r| {
        let at = r.scope();
        body(r);
        r.show("task");
        r.returns(at);
    });
    r.line(&format!(
        "let {task} = {}.spawn(fn({t}) -> Result<{}, {ERRORS}> {{\n{text}}})",
        group.trim_end_matches(".io"),
        ret.text()
    ));
    task
}

/// Waits for `task`, whose result is of type `ret`, or cancels it.
fn join(r: &mut Render<'_>, task: &str, ret: &Ty) {
    r.bind(ret, &format!("{task}.join()?"), false);
    r.show("join");
}

/// A point where another task may run.
fn pause(r: &mut Render<'_>) {
    let io = r.my_io();
    let long = 1 + r.rng.below(3);
    let wait = match r.rng.below(3) {
        0 => format!("{io}.clock.sleep(time.ms({long}))?"),
        _ => format!("{io}.checkpoint()?"),
    };
    r.line(&wait);
}

/// Reads what `path` holds and writes copies of it, a pause between; of a
/// record, copies of one field as well.
fn work(r: &mut Render<'_>, path: &str, ty: &Ty) {
    if let Some((field, inner)) = r.rng.pick(&table::fields(ty)) {
        work(r, &format!("{path}.{field}"), inner);
    }
    let mine = r.bind(ty, path, true);
    for _ in 0..1 + r.rng.below(2) {
        change(r, &mine, ty);
        pause(r);
        r.show("work");
    }
    if ty.is_data() {
        r.tell("whole", path);
    }
}

/// Writes in place to the variable `path`.
fn change(r: &mut Render<'_>, path: &str, ty: &Ty) {
    let ways: Vec<_> = table::GROWS
        .iter()
        .filter(|(what, ..)| Ty::of(what).matches(ty, &mut Binds::default()))
        .collect();
    let Some((_, add, drop)) = r.rng.pick(&ways) else {
        let value = r.fresh_value(ty);
        r.line(&format!("{path} = {value}"));
        r.changes(path);
        return;
    };
    let write = if r.rng.chance(2, 3) { add } else { drop };
    let key = match ty.args.first() {
        Some(key) if write.contains("$k") => r.fresh_value(key),
        _ => String::new(),
    };
    let value = match ty.args.last() {
        Some(value) if write.contains("$v") => r.fresh_value(value),
        _ => String::new(),
    };
    r.line(
        &write
            .replace("$p", path)
            .replace("$k", &key)
            .replace("$v", &value),
    );
    r.changes(path);
}

/// Something in scope that a task can be given, most often a table.
fn shared(r: &mut Render<'_>) -> Place {
    let what = r.rng.pick(table::GROWS).expect("some").0;
    let what = if r.rng.chance(3, 4) { what } else { "D" };
    r.place_or_new(&Ty::of(what), &mut Binds::default(), false)
}

/// The halves of an operation's body: the task's, and its parent's.
fn halves(op: &Op) -> (&[Op], &[Op]) {
    op.body.split_at(op.body.len() / 2)
}

/// Storage captured by a task, which it and its parent both write copies
/// of. The result is taken, or the task cancelled, or left to its group.
pub fn captured<'p>(r: &mut Render<'p>, op: &'p Op) {
    let place = shared(r);
    let (theirs, ours) = halves(op);
    group(r, "spawn", |r| {
        let ret = r.any_type();
        let task = spawn(r, &ret, true, |r| {
            work(r, &place.path, &place.ty);
            r.ops(theirs);
        });
        work(r, &place.path, &place.ty);
        r.ops(ours);
        match r.rng.below(6) {
            0 => r.line(&format!("{task}.cancel()")),
            1 => {
                let cond = r.condition();
                r.line(&format!("if {cond} {{\n{task}.cancel()\n}}"));
            }
            _ => join(r, &task, &ret),
        }
    });
}

/// A value of boxes that crosses twice. In between, one of them has a second
/// owner and is written, so a copy takes its place in storage that is marked
/// already.
pub fn again<'p>(r: &mut Render<'p>, op: &'p Op) {
    let place = r.place_or_new(&Ty::of("Outer"), &mut Binds::default(), true);
    let (path, row) = (&place.path, format!("{}.mid.leaf.row", place.path));
    let words = Ty::of("List<String>");
    group(r, "once", |r| {
        let task = spawn(r, &words, true, |r| r.tell("whole", path));
        join(r, &task, &words);
    });
    r.may_read(&place);
    r.bind(&Ty::of("Mid"), &format!("{path}.mid"), false);
    change(r, &row, &words);
    r.show("between");
    group(r, "again", |r| {
        let ret = r.any_type();
        let task = spawn(r, &ret, true, |r| {
            work(r, &row, &words);
            r.ops(&op.body);
        });
        work(r, &row, &words);
        work(r, path, &place.ty);
        join(r, &task, &ret);
    });
}

/// The type of a message, or of what a `Locked` holds.
fn message(r: &mut Render<'_>) -> Ty {
    random(&mut r.rng, Need::Data, DEPTH - 1)
}

/// Opens a channel of `ty`: the names of its two ends.
fn channel(r: &mut Render<'_>, ty: &Ty, capacity: usize) -> (String, String) {
    let (io, tx, rx) = (r.my_io(), r.fresh("tx"), r.fresh("rx"));
    let ty = ty.text();
    r.line(&format!(
        "let ({tx}, {rx}): (Sender<{ty}>, Receiver<{ty}>) = task.channel({io}, capacity: {capacity})"
    ));
    (tx, rx)
}

/// Sends `value`, and says so when it was not taken.
fn send(r: &mut Render<'_>, tx: &str, value: &str) {
    let io = r.my_io();
    r.line(&format!(
        "match {tx}.send({io}, {value}) {{\nOk(_) => {{}},\nErr(e) => {io}.console.print(f\"#unsent:{{string.debug(e)}}\")?,\n}}"
    ));
}

/// The body of a task that takes messages from `rx` until it closes, and
/// writes copies of each; it returns them all.
fn takes_all<'p>(r: &mut Render<'p>, rx: &str, ty: &Ty, ops: &'p [Op]) {
    let all = Ty::new("List", vec![ty.clone()]);
    let got = r.bind(&all, "[]", true);
    let (io, one) = (r.my_io(), r.fresh("message"));
    r.looped(
        &format!("while let Some({one}) = {rx}.recv({io})?"),
        3,
        false,
        |r| {
            r.declare(&one, ty, false);
            r.line(&format!("{got}.push({one})"));
            work(r, &one, ty);
            r.ops(ops);
        },
    );
    r.tell("closed", &got);
}

/// Messages on a channel, which the sender goes on using.
pub fn sent<'p>(r: &mut Render<'p>, op: &'p Op) {
    let ty = message(r);
    let (theirs, ours) = halves(op);
    let value = r.expr(&ty);
    let value = r.bind(&ty, &value, false);
    group(r, "send", |r| {
        let capacity = 1 + r.rng.below(3);
        let (tx, rx) = channel(r, &ty, capacity);
        let ret = r.any_type();
        let task = spawn(r, &ret, false, |r| takes_all(r, &rx, &ty, theirs));
        for _ in 0..1 + r.rng.below(4) {
            send(r, &tx, &value);
            work(r, &value, &ty);
        }
        r.ops(ours);
        let io = r.my_io();
        r.line(&format!("{tx}.close({io})"));
        join(r, &task, &ret);
    });
}

/// Sends that wait, then go through or find the last `Receiver` gone.
pub fn left_behind<'p>(r: &mut Render<'p>, op: &'p Op) {
    let ty = message(r);
    let ends = Ty::new("Sender", vec![ty.clone()]);
    group(r, "gone", |r| {
        let (out, address) = channel(r, &ends, 1);
        let ret = r.any_type();
        let task = spawn(r, &ret, true, |r| {
            let (tx, rx) = channel(r, &ty, 1);
            send(r, &out, &tx);
            let maybe = Ty::new("Option", vec![ty.clone()]);
            let io = r.my_io();
            r.bind(&maybe, &format!("{rx}.recv({io})?"), true);
            r.ops(&op.body);
            pause(r);
        });
        let (io, to) = (r.my_io(), r.fresh("to"));
        let leaves = r.frame().ret.clone();
        let value = r.fresh_value(&leaves);
        r.line(&format!(
            "guard let Some({to}) = {address}.recv({io})? else {{\nreturn Ok({value})\n}}"
        ));
        let value = r.expr(&ty);
        let value = r.bind(&ty, &value, false);
        for _ in 0..4 {
            send(r, &to, &value);
        }
        work(r, &value, &ty);
        join(r, &task, &ret);
    });
}

/// A `select` between a message, a send that may not be chosen and a timer.
pub fn selects<'p>(r: &mut Render<'p>, op: &'p Op) {
    let ty = message(r);
    group(r, "select", |r| {
        let (tx, rx) = channel(r, &ty, 1);
        let (full, keeps) = channel(r, &ty, 1);
        let ret = r.any_type();
        let task = spawn(r, &ret, true, |r| {
            let value = r.expr(&ty);
            let value = r.bind(&ty, &value, false);
            pause(r);
            send(r, &tx, &value);
            work(r, &value, &ty);
            r.ops(&op.body);
        });
        let value = r.expr(&ty);
        let value = r.bind(&ty, &value, false);
        let (io, got, sent) = (r.my_io(), r.fresh("got"), r.fresh("sent"));
        let taken = r.arm(|r| {
            r.declare(&got, &Ty::new("Option", vec![ty.clone()]), false);
            r.show("taken");
        });
        r.looped("for _ in 0..<3", 3, false, |r| {
            r.line(&format!(
                "select {{\n{got} = {rx}.recv({io}) => {{\n{taken}}},\n{sent} = {full}.send({io}, {value}) => {{\n{io}.console.print(f\"#sent {{string.debug({sent})}}\")?\n}},\n_ = {io}.clock.after(time.ms(2)).recv({io}) => {{\n{io}.console.print(\"#timer\")?\n}},\n}}?"
            ));
        });
        r.line(&format!("let _ = {keeps}"));
        work(r, &value, &ty);
        join(r, &task, &ret);
    });
}

/// A value that two tasks write under a lock, and read copies of.
pub fn locked<'p>(r: &mut Render<'p>, op: &'p Op) {
    let ty = message(r);
    let value = r.expr(&ty);
    let value = r.bind(&ty, &value, false);
    group(r, "locked", |r| {
        let (io, cell) = (r.my_io(), r.fresh("cell"));
        r.line(&format!(
            "let {cell}: task.Locked<{}> = task.locked({io}, {value})",
            ty.text()
        ));
        let ret = r.any_type();
        let task = spawn(r, &ret, true, |r| {
            under_lock(r, &cell, &ty, &op.body, true);
            under_lock(r, &cell, &ty, &[], true);
        });
        under_lock(r, &cell, &ty, &[], false);
        work(r, &value, &ty);
        join(r, &task, &ret);
        under_lock(r, &cell, &ty, &[], false);
    });
}

/// Changes what `cell` holds and works on it. The body that made the cell
/// reads it after the change; one that `shares` it, where such a `read` is an
/// error (`task-locked-read-split`), returns it from the `with`.
fn under_lock<'p>(r: &mut Render<'p>, cell: &str, ty: &Ty, ops: &'p [Op], shares: bool) {
    let (io, state) = (r.my_io(), r.fresh("state"));
    let ret = if shares { ty.clone() } else { r.any_type() };
    let mut frame = Frame::new(None, ret.clone());
    frame.traps = r.frame().traps;
    let text = r.framed(frame, |r| {
        let at = r.scope();
        r.declare(&state, ty, true);
        change(r, &state, ty);
        r.ops(ops);
        if shares {
            r.settle(at);
            r.line(&format!("return {state}"));
        } else {
            r.returns(at);
        }
    });
    let given = r.bind(
        &ret,
        &format!(
            "{cell}.with({io}, fn(mut {state}) -> {} {{\n{text}}})?",
            ret.text()
        ),
        false,
    );
    let now = if shares {
        given
    } else {
        r.bind(ty, &format!("{cell}.read({io})?"), false)
    };
    work(r, &now, ty);
}

/// One body for each item of a list, some at once, with storage they share.
pub fn each<'p>(r: &mut Render<'p>, op: &'p Op) {
    let place = shared(r);
    let items = r.place_or_new(&Ty::of("List<D>"), &mut Binds::default(), false);
    let Some(item) = items.ty.args.first().cloned() else {
        return;
    };
    let ret = message(r);
    let (io, t, x) = (r.my_io(), r.fresh("t"), r.fresh("x"));
    let mut frame = Frame::new(Some(t.clone()), ret.clone());
    (frame.fails, frame.traps) = (true, r.frame().traps);
    r.times *= 3;
    let text = r.framed(frame, |r| {
        let at = r.scope();
        r.declare(&x, &item, false);
        work(r, &place.path, &place.ty);
        r.ops(&op.body);
        r.show("each");
        r.returns(at);
    });
    r.times /= 3;
    let limit = 1 + r.rng.below(3);
    let done = r.fresh("done");
    r.line(&format!(
        "let {done}: List<Result<{ret}, {ERRORS}>> = task.each({io}, {}.slice(from: 0, to: 3), fn({t}, {x}) -> Result<{ret}, {ERRORS}> {{\n{text}}}, limit: {limit})",
        items.path,
        ret = ret.text(),
    ));
    r.tell("done", &done);
    r.show("done");
}

/// Copies of a `Sender` in a list, a record and a closure, each let go in
/// its own way, one list of them as a loop walks it, while a task receives
/// until the last is.
pub fn handles<'p>(r: &mut Render<'p>, op: &'p Op) {
    let words = Ty::of("List<String>");
    let ty = if r.rng.chance(1, 2) {
        words.clone()
    } else {
        message(r)
    };
    // No build has a generic record that holds a `Sender`.
    let (holds, held) = if ty == words {
        ("Held".into(), ["Held(tx: ", "note: ", ")"])
    } else {
        (format!("(Sender<{}>, String)", ty.text()), ["(", "", ")"])
    };
    group(r, "handles", |r| {
        let (io, ends, rx, text) = (r.my_io(), r.fresh("ends"), r.fresh("rx"), ty.text());
        r.line(&format!(
            "var {ends}: List<Sender<{text}>> = []\nlet {rx}: Receiver<{text}> = opened({io}, mut {ends})"
        ));
        let ret = r.any_type();
        let task = spawn(r, &ret, false, |r| takes_all(r, &rx, &ty, &op.body));
        let value = r.expr(&ty);
        let value = r.bind(&ty, &value, false);
        let (kept, one, call) = (r.fresh("kept"), r.fresh("tx"), r.fresh("f"));
        r.line(&format!("var {kept}: List<{holds}> = []"));
        let inside = r.arm(|r| {
            send(r, &one, &value);
            r.line(&format!(
                "{kept}.push({}{one}, {}f\"held {{n}}\"{})\nlet {call} = fn(io: Io) -> Bool {{ {one}.send(io, {value}).is_ok() }}\n{io}.console.print(f\"#sends {{{call}({io})}}\")?",
                held[0], held[1], held[2]
            ));
        });
        r.line(&format!(
            "match {ends}.pop() {{\nSome({one}) => {{\n{inside}}},\nNone => {{}},\n}}"
        ));
        pause(r);
        work(r, &value, &ty);
        // A pass lets go of a `Sender` only when no other name has the list.
        let mut last = vec![format!("{kept} = []")];
        let (other, each) = (r.fresh("ends"), r.fresh("tx"));
        let shares = r.rng.chance(2, 3);
        if shares {
            r.line(&format!("var {other}: List<Sender<{text}>> = {ends}"));
            last.push(format!("{other} = []"));
        }
        let sends = r.block(|r| {
            r.line(&format!("{ends} = []"));
            send(r, &each, &value);
            pause(r);
        });
        r.line(&format!("for {each} in {ends} {{\n{sends}}}"));
        if shares {
            r.line(&format!(
                "{io}.console.print(f\"#walked {{{other}.len()}}\")?\nlet _ = {other}"
            ));
        }
        if r.rng.chance(1, 2) {
            last.reverse();
        }
        for line in last {
            r.line(&line);
            pause(r);
            r.show("dropped");
        }
        r.line(&format!("let _ = {ends}\nlet _ = {kept}"));
        join(r, &task, &ret);
    });
}

/// A loop over the ends of some channels that its body lets go of: each
/// pass waits until the channel of the pass before it has closed, which it
/// has only when that pass let go of its item.
pub fn passes<'p>(r: &mut Render<'p>, _: &'p Op) {
    let ty = message(r);
    let value = r.expr(&ty);
    let value = r.bind(&ty, &value, false);
    let (io, text) = (r.my_io(), ty.text());
    let [walk, ends, rx, n, last, held, message] =
        ["walk", "ends", "rx", "n", "last", "held", "message"].map(|name| r.fresh(name));
    let item = format!("(List<Sender<{text}>>, Receiver<{text}>)");
    let (of, add, over, each) = match r.rng.below(3) {
        0 => (
            format!("List<{item}>"),
            format!("{walk}.push(({ends}, {rx}))"),
            walk.clone(),
            String::new(),
        ),
        1 => (
            format!("Map<Int, {item}>"),
            format!("let _ = {walk}.insert({n}, ({ends}, {rx}))"),
            walk.clone(),
            "_, ".to_string(),
        ),
        _ => (
            format!("List<(Int, {item})>"),
            format!("{walk}.push(({n}, ({ends}, {rx})))"),
            format!("Map.from({walk})"),
            "_, ".to_string(),
        ),
    };
    let none = if of.starts_with("Map") {
        "Map.from([])"
    } else {
        "[]"
    };
    let at = if each.is_empty() { "_" } else { &n };
    let many = 2 + r.rng.below(3);
    r.line(&format!(
        "var {walk}: {of} = {none}\nfor {at} in 0..<{many} {{\nvar {ends}: List<Sender<{text}>> = []\nlet {rx}: Receiver<{text}> = opened({io}, mut {ends})\n{add}\n}}\nvar {last}: List<Receiver<{text}>> = []"
    ));
    let named = r.rng.chance(1, 2);
    let body = r.block(|r| {
        r.line(&format!(
            "{walk} = {none}\nfor {rx} in {last} {{\nwhile let Some({message}) = {rx}.recv({io})? {{\n{io}.console.print(f\"#passed {{string.debug({message})}}\")?\n}}\n{io}.console.print(\"#let go\")?\n}}"
        ));
        if named {
            r.line(&format!("let ({ends}, {rx}) = {held}"));
        }
        let one = r.fresh("tx");
        let sends = r.block(|r| send(r, &one, &value));
        r.line(&format!(
            "match {ends}.first() {{\nSome({one}) => {{\n{sends}}},\nNone => {{}},\n}}\n{last} = [{rx}]"
        ));
        pause(r);
    });
    let part = if named {
        held
    } else {
        format!("({ends}, {rx})")
    };
    let part = if each.is_empty() {
        part
    } else {
        format!("({each}{part})")
    };
    r.line(&format!("for {part} in {over} {{\n{body}}}"));
    r.show("passes");
    lets_go(r, &text, "List");
    lets_go(r, &text, "Map");
}

/// Where the collection of [`lets_go`]'s loop is, by the tag it prints: made
/// in the header, in a variable the body leaves alone, or in one it puts
/// another value in, on its first pass or on a later one.
const HELD: [&str; 4] = ["header", "untouched", "first", "later"];

/// What the pattern of [`lets_go`]'s loop does with the part of an item that
/// holds the `Sender`s, by the tag it prints.
const PARTS: [&str; 4] = ["named", "unnamed", "wild", "only"];

/// The tags [`lets_go`] prints.
pub fn loops() -> impl Iterator<Item = String> {
    let made = |of: &str| {
        let all = HELD.iter().flat_map(|h| PARTS.iter().map(move |p| (h, p)));
        all.map(|(held, part)| tag(of, held, part))
            .collect::<Vec<_>>()
    };
    made("List").into_iter().chain(made("Map"))
}

fn tag(of: &str, held: &str, part: &str) -> String {
    format!("{of}-{held}-{part}")
}

/// A loop over a `List` or `Map` whose items each hold the last `Sender`s of
/// a channel of `text`. Every pass, and what follows the loop, prints which
/// channels have closed: those of the passes before this one, unless
/// something else still holds the items, and never its own or a later one.
/// A loop left by `break` lets go of the later ones as it is left.
fn lets_go(r: &mut Render<'_>, text: &str, of: &str) {
    let io = r.my_io();
    let held = *r.rng.pick(&HELD).expect("there are some");
    let part = *r.rng.pick(&PARTS).expect("there are some");
    let [ends, items, n, key, txs] = ["ends", "items", "n", "key", "txs"].map(|name| r.fresh(name));
    let list = format!("keyed({io}, mut {ends}, many: 3)");
    let (ty, value, none) = match of {
        "Map" => ("Map<Int, ", format!("Map.from({list})"), "Map.from([])"),
        _ => ("List<(Int, ", list, "[]"),
    };
    let close = if of == "Map" { ">" } else { ")>" };
    r.line(&format!("var {ends}: List<Receiver<{text}>> = []"));
    // The pass that lets go of the collection.
    let at = match held {
        "first" => Some(1),
        "later" => Some(2 + r.rng.below(2)),
        _ => None,
    };
    let over = if held == "header" {
        value
    } else {
        r.line(&format!(
            "var {items}: {ty}List<Sender<{text}>>{close} = {value}"
        ));
        items.clone()
    };
    let (pat, shown) = match part {
        "named" => (
            format!("({key}, {txs})"),
            format!(" {{{key}}} {{{txs}.len()}}"),
        ),
        "unnamed" => (format!("({key}, _)"), format!(" {{{key}}}")),
        "wild" => ("_".to_string(), String::new()),
        _ => (format!("(_, {txs})"), format!(" {{{txs}.len()}}")),
    };
    let tag = tag(of, held, part);
    let empties = at.map_or(String::new(), |at| {
        format!("if {n} == {at} {{\n{items} = {none}\n}}\n")
    });
    let after =
        format!("{io}.console.print(f\"#{tag} after {{string.debug(shut({io}, {ends}))}}\")?");
    // Some loops leave before the last pass, with items still to come.
    let leaves = if r.rng.chance(1, 3) {
        format!("if {n} == {} {{\nbreak\n}}\n", 1 + r.rng.below(2))
    } else {
        String::new()
    };
    r.line(&format!(
        "var {n} = 0\nfor {pat} in {over} {{\n{n} = {n} + 1\n{empties}{io}.console.print(f\"#{tag} {{{n}}}{shown} {{string.debug(shut({io}, {ends}))}}\")?\n{leaves}}}\n{after}"
    ));
    if held == "untouched" {
        // Only now does the variable let go of them.
        r.line(&format!("{items} = {none}\n{after}"));
    }
}

/// Reads of a file into a buffer that others may hold a view of, and a file
/// that a task takes.
pub fn refill<'p>(r: &mut Render<'p>, _: &'p Op) {
    let io = r.my_io();
    let buffer = r.place_or_new(&Ty::of("Bytes"), &mut Binds::default(), true);
    r.bind(
        &Ty::of("Bytes"),
        &format!("{}.slice(from: 1, to: 6)", buffer.path),
        false,
    );
    r.may_read(&buffer);
    let text = r.expr(&Ty::of("String"));
    let text = r.bind(&Ty::of("String"), &text, false);
    let max = 1 + r.rng.below(12);
    r.line(&format!(
        "{io}.console.print(f\"#read {{string.debug(refilled({io}, mut {}, text: {text}, max: {max}))}}\")?",
        buffer.path
    ));
    r.show("refill");
    r.line(&format!(
        "{io}.console.print(f\"#file {{string.debug(taken({io}, text: {text}))}}\")?"
    ));
}
