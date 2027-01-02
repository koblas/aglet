//! The operations a generated program is a list of.

use crate::render::{ERRORS, Frame, Render, STOPS, Sig};
use crate::rng::Rng;
use crate::table::{self, Call};
use crate::tasks;
use crate::ty::{Binds, DEPTH, SHAPES, Ty};

/// One operation: rendering takes every choice from `entropy` alone, and
/// the operands from what is in scope, so any subset of a program's
/// operations is a program.
#[derive(Clone)]
pub struct Op {
    pub kind: &'static Kind,
    pub entropy: u64,
    pub body: Vec<Op>,
}

#[derive(Clone)]
pub struct Program {
    /// The functions, and the operations of `run` in between.
    pub ops: Vec<Op>,
}

pub struct Kind {
    /// The tag it prints when it runs; the calls print their own.
    pub name: &'static str,
    /// How often it is picked, against the others.
    weight: usize,
    /// Whether it is left out where there is no `Io`.
    pub io: bool,
    /// Whether what it prints may depend on the order that tasks run in, or on
    /// how long they take.
    timed: bool,
    /// Whether it is an item of the module.
    pub top: bool,
    /// The most operations it holds; none means it is no block.
    body: usize,
    pub render: Rendered,
}

type Rendered = for<'p> fn(&mut Render<'p>, &'p Op);

const fn kind(name: &'static str, weight: usize, render: Rendered) -> Kind {
    Kind {
        name,
        weight,
        io: false,
        timed: false,
        // An item is not picked among operations.
        top: weight == 0,
        body: 0,
        render,
    }
}

impl Kind {
    const fn holds(self, body: usize) -> Kind {
        Kind { body, ..self }
    }

    const fn with_io(self) -> Kind {
        Kind { io: true, ..self }
    }

    const fn timed(self) -> Kind {
        Kind {
            timed: true,
            ..self
        }
    }
}

pub static KINDS: &[Kind] = &[
    kind("fn", 0, function).holds(6),
    kind("let", 4, declare),
    kind("copy", 4, copy),
    kind("", 12, call),
    kind("", 3, higher).holds(2),
    kind("assign", 4, assign),
    kind("invoke", 4, invoke).with_io(),
    kind("if", 2, branch).holds(3),
    kind("for", 2, walk).holds(3),
    kind("while", 1, drain).holds(2),
    kind("grow", 1, grow),
    kind("", 1, reuse),
    kind("match", 3, arms).holds(2),
    kind("guard", 2, guard),
    kind("unpack", 2, unpack),
    kind("exit", 2, exit),
    kind("defer", 1, defer).with_io(),
    kind("closure", 2, closures).holds(2),
    kind("isolate", 2, tasks::isolate).holds(4).with_io(),
    kind("within", 1, tasks::within).holds(3).with_io().timed(),
    kind("waits", 1, tasks::waits).with_io().timed(),
    kind("spawn", 2, tasks::captured).holds(4).with_io().timed(),
    kind("again", 1, tasks::again).holds(2).with_io().timed(),
    kind("send", 1, tasks::sent).holds(3).with_io().timed(),
    kind("gone", 1, tasks::left_behind)
        .holds(2)
        .with_io()
        .timed(),
    kind("select", 1, tasks::selects).holds(2).with_io().timed(),
    kind("locked", 1, tasks::locked).holds(2).with_io().timed(),
    kind("each", 1, tasks::each).holds(2).with_io().timed(),
    kind("handles", 1, tasks::handles)
        .holds(2)
        .with_io()
        .timed(),
    kind("passes", 1, tasks::passes).with_io().timed(),
    kind("refill", 1, tasks::refill).with_io(),
    kind("last", 2, last_use).with_io(),
];

/// A `par_map` whose items are work for more than one worker. Only
/// [`Program::shared_out`] has it.
static SHARES: Kind = kind("", 1, shares).holds(2);

/// What a run may come to, by the tag it prints: each must be met too.
const ENDS: &[&str] = &[
    "err", "trap", "late", "Closed", "timer", "sent", "taken", "sends", "walked", "read", "file",
];

/// What the output of enough programs must hold: that each operation, each
/// call and each type of a variable was not only written but run, and each
/// end met.
pub fn wanted() -> Vec<String> {
    let kinds = KINDS.iter().map(|k| k.name.to_string());
    let calls = [table::calls(false), table::calls(true)].concat();
    let types = SHAPES.iter().map(|(text, _)| Ty::of(text).head.to_string());
    let ends = ENDS.iter().map(|end| (*end).to_string());
    let calls = calls.iter().map(|c| c.tag());
    let reuses = table::REUSES.iter().map(|r| r.tag.to_string());
    let all = kinds.chain(calls).chain(reuses).chain(types).chain(ends);
    let all = all.chain(tasks::loops());
    all.filter(|tag| !tag.is_empty()).collect()
}

/// What `stdout` shows of [`wanted`].
pub fn seen(stdout: &str) -> impl Iterator<Item = String> + '_ {
    let tags = stdout
        .lines()
        .filter_map(|l| l.strip_prefix('#')?.split(' ').next());
    tags.flat_map(|tag| tag.split([':', '+'])).map(String::from)
}

/// How deep blocks nest.
const NESTED: usize = 2;

impl Program {
    /// The program of `seed`.
    pub fn new(seed: u64) -> Program {
        let mut rng = Rng::new(seed);
        let function = KINDS.iter().find(|k| k.top).expect("a function");
        let mut ops: Vec<Op> = (0..1 + rng.below(4))
            .map(|_| Op {
                kind: function,
                entropy: rng.next(),
                body: body(&mut rng, function.body, NESTED),
            })
            .collect();
        let main = 12 + rng.below(16);
        ops.extend((0..main).map(|_| op(&mut rng, NESTED)));
        Program { ops }
    }

    /// What is left of the program without the operations that start tasks or
    /// have a deadline, with three [`SHARES`] put in, one before all others: it
    /// prints the same however many workers run the items.
    pub fn shared_out(&self) -> Program {
        fn left(ops: &[Op]) -> Vec<Op> {
            let kept = ops.iter().filter(|op| !op.kind.timed);
            kept.map(|op| Op {
                body: left(&op.body),
                ..op.clone()
            })
            .collect()
        }
        let mut ops = left(&self.ops);
        let mut rng = Rng::new(self.ops.first().map_or(0, |op| op.entropy));
        for most in [1, ops.len() + 1, ops.len() + 1] {
            let shares = Op {
                kind: &SHARES,
                entropy: rng.next(),
                body: body(&mut rng, SHARES.body, 0),
            };
            ops.insert(rng.below(most), shares);
        }
        Program { ops }
    }
}

fn op(rng: &mut Rng, deep: usize) -> Op {
    let kind = rng.weighted(
        KINDS,
        |k| if deep == 0 && k.body > 0 { 0 } else { k.weight },
    );
    Op {
        kind,
        entropy: rng.next(),
        body: body(rng, kind.body, deep.saturating_sub(1)),
    }
}

fn body(rng: &mut Rng, most: usize, deep: usize) -> Vec<Op> {
    let many = if most == 0 { 0 } else { 1 + rng.below(most) };
    (0..many).map(|_| op(rng, deep)).collect()
}

/// A function of the module: it returns a `Result`, and writes through its
/// `mut` parameters.
fn function<'p>(r: &mut Render<'p>, op: &'p Op) {
    let many = 1 + r.rng.below(3);
    let params: Vec<(bool, Ty)> = (0..many)
        .map(|_| (r.rng.chance(1, 2), r.any_type()))
        .collect();
    let ret = if r.rng.chance(1, 2) {
        params.last().map(|(_, ty)| ty.clone())
    } else {
        None
    };
    let ret = ret.unwrap_or_else(|| r.any_type());
    let name = format!("f{}", r.sigs.len());
    let mut frame = Frame::new(Some("io".into()), ret.clone());
    frame.fails = true;
    r.take_cost();
    let text = r.framed(frame, |r| {
        let scope = r.scope();
        for (at, (mutable, ty)) in params.iter().enumerate() {
            r.declare(&param(at), ty, *mutable);
        }
        r.show("fn");
        r.ops(&op.body);
        r.show("ends");
        r.returns(scope);
    });
    let cost = r.take_cost();
    let labeled: Vec<String> = params
        .iter()
        .enumerate()
        .map(|(at, (mutable, ty))| {
            let mark = if *mutable { "mut " } else { "" };
            format!("{}: {mark}{}", param(at), ty.text())
        })
        .collect();
    r.out.push_str(&format!(
        "\nfn {name}(io: Io, n: Int; {}) -> Result<{}, {ERRORS}> {{\n{STOPS}{text}}}\n",
        labeled.join(", "),
        ret.text()
    ));
    r.sigs.push(Sig {
        name,
        params,
        ret,
        cost,
    });
}

fn param(at: usize) -> String {
    format!("arg{at}")
}

fn declare<'p>(r: &mut Render<'p>, _: &'p Op) {
    let ty = r.any_type();
    let value = r.build(&ty, 0);
    let mutable = r.rng.chance(3, 4);
    r.bind(&ty, &value, mutable);
    r.show(&format!("let:{}", ty.heads().join("+")));
}

/// Another name for storage that has one: whole, a part, or twice in one
/// value.
fn copy<'p>(r: &mut Render<'p>, _: &'p Op) {
    let place = r.place_or_new(&Ty::of("T"), &mut Binds::default(), false);
    let (ty, value) = match r.rng.below(4) {
        0 if place.ty.depth() < DEPTH => (
            Ty::new("List", vec![place.ty.clone()]),
            format!("[{}, {}]", place.path, place.path),
        ),
        _ => (place.ty.clone(), place.path.clone()),
    };
    if r.rng.chance(1, 5) {
        r.retire(&place);
    }
    let mutable = r.rng.chance(3, 4);
    r.bind(&ty, &value, mutable);
    r.show("copy");
}

fn call<'p>(r: &mut Render<'p>, _: &'p Op) {
    if let Some(call) = r.rng.pick(&table::calls(false)).copied() {
        calls_one(r, call);
    }
}

/// A call that is given a closure, which runs the operations inside.
fn higher<'p>(r: &mut Render<'p>, op: &'p Op) {
    if let Some(call) = r.rng.pick(&table::calls(true)).copied() {
        r.body = Some(&op.body);
        calls_one(r, call);
        r.body = None;
    }
}

fn shares<'p>(r: &mut Render<'p>, op: &'p Op) {
    r.body = Some(&op.body);
    calls_one(r, &table::SHARES);
    r.body = None;
}

/// Renders `call`, and keeps what it gives or drops it.
fn calls_one(r: &mut Render<'_>, call: &'static Call) {
    let mut binds = Binds::default();
    let text = r.fill(call.text, &mut binds);
    let gives = Ty::of(call.gives).filled(&mut r.rng, &mut binds, 1);
    if gives.is_unit() {
        r.line(&text);
    } else if gives.depth() > DEPTH + 1 || r.rng.chance(1, 4) {
        r.line(&format!("let _: {} = {text}", gives.text()));
    } else {
        let mutable = r.rng.chance(1, 2);
        r.bind(&gives, &text, mutable);
    }
    r.show(&call.tag());
}

fn assign<'p>(r: &mut Render<'p>, _: &'p Op) {
    let place = r.place_or_new(&Ty::of("T"), &mut Binds::default(), true);
    let value = r.expr(&place.ty);
    r.line(&format!("{} = {value}", place.path));
    r.show("assign");
}

/// A call of one of the program's functions.
fn invoke<'p>(r: &mut Render<'p>, _: &'p Op) {
    let sigs = r.sigs.clone();
    let Some(sig) = r.rng.pick(&sigs) else { return };
    if !r.affords(sig.cost) {
        return;
    }
    let mut args = vec![r.my_io(), format!("n + {}", r.rng.below(3))];
    for (at, (mutable, ty)) in sig.params.iter().enumerate() {
        let value = if *mutable {
            format!(
                "mut {}",
                r.place_or_new(ty, &mut Binds::default(), true).path
            )
        } else {
            r.expr(ty)
        };
        args.push(format!("{}: {value}", param(at)));
    }
    let text = format!("{}({})", sig.name, args.join(", "));
    let got = r.fresh("got");
    if r.frame().fails {
        r.line(&format!("let {got}: {} = {text}?", sig.ret.text()));
        r.declare(&got, &sig.ret, false);
    } else {
        let kept = r.arm(|r| {
            r.declare(&got, &sig.ret, false);
            r.show("met");
        });
        let io = r.my_io();
        r.line(&format!(
            "match {text} {{\nOk({got}) => {{\n{kept}}},\nErr(e) => {io}.console.print(f\"#err {{string.debug(e)}}\")?,\n}}"
        ));
    }
    r.show("invoke");
}

fn branch<'p>(r: &mut Render<'p>, op: &'p Op) {
    let cond = r.condition();
    let yes = r.block(|r| {
        r.show("if");
        r.ops(&op.body);
    });
    r.line(&format!("if {cond} {{\n{yes}}}"));
}

/// A loop over a value that its body changes.
fn walk<'p>(r: &mut Render<'p>, op: &'p Op) {
    let &(over, by, pattern, types, writes) = r.rng.pick(table::LOOPS).expect("some");
    let mut binds = Binds::default();
    let mutable = r.rng.chance(2, 3);
    let place = r.place_or_new(&Ty::of(over), &mut binds, mutable);
    let (count, a, b) = (r.fresh("count"), r.fresh("a"), r.fresh("b"));
    let named = |text: &str| {
        text.replace("$a", &a)
            .replace("$b", &b)
            .replace("$p", &place.path)
    };
    r.line(&format!("var {count} = 0"));
    let header = format!("for {} in {}{by}", named(pattern), place.path);
    r.looped(&header, 4, true, |r| {
        r.stops_after(&count);
        for (name, ty) in [&a, &b].into_iter().zip(types) {
            r.declare(name, &Ty::of(ty).with(&binds), false);
        }
        if mutable && let Some(write) = r.rng.pick(writes) {
            r.line(&named(write));
        }
        r.ops(&op.body);
        r.show("for");
    });
}

/// A loop that takes a queue apart from its end.
fn drain<'p>(r: &mut Render<'p>, op: &'p Op) {
    let &(from, take) = r.rng.pick(table::TAKES).expect("some");
    let place = r.place_or_new(&Ty::of(from), &mut Binds::default(), true);
    let Some(ty) = place.ty.args.first().cloned() else {
        return;
    };
    let (count, item) = (r.fresh("count"), r.fresh("item"));
    r.line(&format!("var {count} = 0"));
    let header = format!("while let Some({item}) = {}.{take}()", place.path);
    r.looped(&header, 4, true, |r| {
        r.stops_after(&count);
        r.declare(&item, &ty, false);
        r.ops(&op.body);
        r.show("while");
    });
}

/// Grows a table past the sizes its storage grows at, empties some, and
/// puts a `Map` back in the order of its walk.
fn grow<'p>(r: &mut Render<'p>, _: &'p Op) {
    if !r.once() {
        return;
    }
    let &(what, add, drop) = r.rng.pick(table::GROWS).expect("some");
    let place = r.place_or_new(&Ty::of(what), &mut Binds::default(), true);
    let i = r.fresh("i");
    let key = key(&place.ty, &i);
    let value = match place.ty.args.last() {
        Some(ty) if add.contains("$v") => r.build(ty, 2),
        _ => String::new(),
    };
    let named = |text: &str| {
        text.replace("$p", &place.path)
            .replace("$k", &key)
            .replace("$v", &value)
    };
    let many = 4 + r.rng.below(24);
    let fewer = r.rng.below(many + 4);
    // A pass that has no key has no use for its number.
    let bound = |text: &str| {
        if text.contains("$k") {
            i.clone()
        } else {
            "_".into()
        }
    };
    r.line(&format!(
        "for {} in 0..<{many} {{\n{}\n}}\nfor {} in 0..<{fewer} {{\n{}\n}}",
        bound(add),
        named(add),
        bound(drop),
        named(drop)
    ));
    if place.ty.head == "Map" {
        r.line(&named(
            "for (k, v) in $p {\nlet _ = $p.remove(k)\n$p.insert(k, v)\n}",
        ));
    }
    r.show(&format!("grow:{}", place.ty.head));
}

/// The key number `i` of a table of type `ty`.
fn key(ty: &Ty, i: &str) -> String {
    match ty.args.first().map(|t| t.head) {
        Some("Int") => i.to_string(),
        Some("Char") => format!("Char.of(97 + {i}).or('k')"),
        Some("Key") => format!("Key(n: ({i}) % 5, s: f\"k{{{i}}}\")"),
        _ => format!("f\"k{{{i}}}\""),
    }
}

/// Storage that both its owners change where something was taken out.
fn reuse<'p>(r: &mut Render<'p>, _: &'p Op) {
    let of = r.rng.pick(table::REUSES).expect("some");
    let p = r.place_or_new(&Ty::of(of.ty), &mut Binds::default(), true);
    let (q, i) = (r.fresh("v"), r.fresh("id"));
    let write = |r: &mut Render<'p>, text: &str| {
        let mut text = text.replace("$p", &p.path).replace("$q", &q);
        text = text.replace("$i", &i);
        for k in 1..=4 {
            text = text.replace(&format!("${k}"), &key(&p.ty, &format!("n + {}", 40 + k)));
        }
        while let (true, Some(ty)) = (text.contains("$v"), p.ty.args.last()) {
            let value = r.fresh_value(ty);
            text = text.replacen("$v", &value, 1);
        }
        r.line(&text);
    };
    write(r, of.before);
    r.line(&format!("var {q}: {} = {}", p.ty.text(), p.path));
    r.declare(&q, &p.ty, true);
    for after in of.after {
        write(r, after);
        if after.contains("$q") {
            r.changes(&q);
        }
        r.show(of.tag);
    }
}

/// A variable's last use, on one path only.
fn last_use<'p>(r: &mut Render<'p>, _: &'p Op) {
    let Some(place) = r.place(&Ty::of("D"), &mut Binds::default(), false) else {
        return;
    };
    let cond = r.condition();
    let yes = r.block(|r| r.tell("last", &place.path));
    r.retire(&place);
    r.line(&format!("if {cond} {{\n{yes}}}"));
    r.show("after");
}

/// A `match` whose arm binds parts of a place that it then assigns over.
fn arms<'p>(r: &mut Render<'p>, op: &'p Op) {
    let wanted = ["Option<T>", "Message", "Shape", "Chain"];
    let want = Ty::of(r.rng.pick(&wanted).expect("some"));
    let mut binds = Binds::default();
    let mutable = r.rng.chance(2, 3);
    let place = r.place_or_new(&want, &mut binds, mutable);
    let makes = match place.ty.args.first() {
        Some(inner) => vec![("Some", vec![("", inner.clone())]), ("None", Vec::new())],
        None => table::makes(&place.ty),
    };
    // The arm most likely to be taken cannot be known: the last has most
    // in it, but for an `Option`.
    let chosen = match want.head {
        "Option" => 0,
        _ => r.rng.below(makes.len()),
    };
    let value = mutable.then(|| r.fresh_value(&place.ty));
    let mut text = String::new();
    for (at, (make, fields)) in makes.iter().enumerate() {
        let names: Vec<String> = fields.iter().map(|_| r.fresh("part")).collect();
        let bound: Vec<String> = match fields.as_slice() {
            [_] => names.clone(),
            _ => fields
                .iter()
                .zip(&names)
                .map(|((field, _), name)| format!("{field}: {name}"))
                .collect(),
        };
        let pattern = match bound.len() {
            0 => (*make).to_string(),
            _ => format!("{make}({})", bound.join(", ")),
        };
        let arm = r.arm(|r| {
            for ((_, ty), name) in fields.iter().zip(&names) {
                r.declare(name, ty, false);
            }
            if at == chosen {
                if let Some(value) = &value {
                    r.line(&format!("{} = {value}", place.path));
                }
                r.ops(&op.body);
            }
            r.show("match");
        });
        text.push_str(&format!("{pattern} => {{\n{arm}}},\n"));
    }
    r.line(&format!("match {} {{\n{text}}}", place.path));
    r.show("matched");
}

/// `guard let`, whose name keeps part of a place that is assigned over.
fn guard<'p>(r: &mut Render<'p>, _: &'p Op) {
    let Some(leave) = r.leave() else { return };
    let mutable = r.rng.chance(2, 3);
    let place = r.place_or_new(&Ty::of("Option<T>"), &mut Binds::default(), mutable);
    let Some(ty) = place.ty.args.first().cloned() else {
        return;
    };
    let name = r.fresh("held");
    r.line(&format!(
        "guard let Some({name}) = {} else {{\n{leave}\n}}",
        place.path
    ));
    r.declare(&name, &ty, false);
    if mutable {
        let value = r.fresh_value(&place.ty);
        r.line(&format!("{} = {value}", place.path));
    }
    r.show("guard");
}

/// Takes a tuple or a record apart, then assigns over it.
fn unpack<'p>(r: &mut Render<'p>, _: &'p Op) {
    let wanted = ["(T, U)", "Pair", "Cell<T>", "Outer", "Leaf", "Wide"];
    let want = Ty::of(r.rng.pick(&wanted).expect("some"));
    let mutable = r.rng.chance(2, 3);
    let place = r.place_or_new(&want, &mut Binds::default(), mutable);
    let fields = match want.head {
        "()" => place.ty.args.iter().map(|t| ("", t.clone())).collect(),
        _ => table::fields(&place.ty),
    };
    let names: Vec<String> = fields.iter().map(|_| r.fresh("part")).collect();
    let bound: Vec<String> = fields
        .iter()
        .zip(&names)
        .map(|((field, _), name)| match *field {
            "" => name.clone(),
            field => format!("{field}: {name}"),
        })
        .collect();
    let head = want.head.trim_matches(['(', ')']);
    r.line(&format!(
        "let {head}({}) = {}",
        bound.join(", "),
        place.path
    ));
    for ((_, ty), name) in fields.iter().zip(&names) {
        r.declare(name, ty, false);
    }
    if mutable {
        let value = r.fresh_value(&place.ty);
        r.line(&format!("{} = {value}", place.path));
    }
    r.show("unpack");
}

/// Leaves the block, on a path that a run-time number picks.
fn exit<'p>(r: &mut Render<'p>, _: &'p Op) {
    let Some(leave) = r.leave() else { return };
    let cond = r.condition();
    r.line(&format!("if {cond} {{\n{leave}\n}}"));
    r.show("exit");
}

fn defer<'p>(r: &mut Render<'p>, _: &'p Op) {
    let Some(place) = r.place(&Ty::of("D"), &mut Binds::default(), false) else {
        return;
    };
    let io = r.my_io();
    r.line(&format!(
        "defer {io}.console.print(f\"#defer {{string.debug({})}}\")?",
        place.path
    ));
}

/// Closures that capture, kept in a variable and in a list, called twice,
/// and what they captured changed in between.
fn closures<'p>(r: &mut Render<'p>, op: &'p Op) {
    let captured = r.place_or_new(&Ty::of("D"), &mut Binds::default(), true);
    let ty = Ty::new("fn", vec![r.any_type(), captured.ty.clone()]);
    let (Some(param), ret) = (ty.args.first().cloned(), captured.ty.clone()) else {
        return;
    };
    r.may_read(&captured);
    r.body = Some(&op.body);
    let made = r.closure(std::slice::from_ref(&param), &ret);
    r.body = None;
    let f = r.bind(&ty, &made, false);
    let g = r.fresh("p");
    let fs = r.bind(
        &Ty::new("List", vec![ty.clone()]),
        &format!(
            "[{f}, fn({g}: {}) -> {} {{\nlet _ = {g}\nreturn {}\n}}]",
            param.text(),
            ret.text(),
            captured.path
        ),
        false,
    );
    let arg = r.expr(&param);
    let first = r.bind(&ret, &format!("{f}({arg})"), true);
    let value = r.expr(&ret);
    r.line(&format!("{} = {value}", captured.path));
    r.show("closure");
    let (h, arg) = (r.fresh("f"), r.expr(&param));
    let calls = r.block(|r| {
        let got = r.bind(&ret, &format!("{h}({arg})"), false);
        r.tell("called", &got);
    });
    if r.io().is_some() {
        r.line(&format!("for {h} in {fs} {{\n{calls}}}"));
    } else {
        r.line(&format!("for {h} in {fs} {{\n{first} = {h}({arg})\n}}"));
        r.changes(&first);
    }
}
