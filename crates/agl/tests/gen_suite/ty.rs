//! The types of a generated program: what there is, what each may be used
//! for, and how it is written.

use crate::rng::Rng;

/// A type: a name and its arguments. `()` is the tuple, `fn` a function
/// (its result last). In a pattern, a name of one capital letter stands for
/// any type; `D` for one that is `Data`, `O` for one that is `Ord`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ty {
    pub head: &'static str,
    pub args: Vec<Ty>,
}

/// What the letters of a pattern stand for.
#[derive(Clone, Default)]
pub struct Binds(Vec<(&'static str, Ty)>);

/// What a type is wanted for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Need {
    Any,
    Data,
    Ord,
}

impl Need {
    fn met_by(self, ty: &Ty) -> bool {
        match self {
            Need::Any => true,
            Need::Data => ty.is_data(),
            Need::Ord => ty.is_ord(),
        }
    }
}

/// Every type a variable may have, by its shape, with its weight. A letter
/// is filled in with another of them, up to [`DEPTH`] deep.
pub const SHAPES: &[(&str, usize)] = &[
    ("Int", 3),
    ("Bool", 1),
    ("Char", 2),
    ("String", 5),
    ("Bytes", 2),
    ("List<T>", 6),
    ("Option<T>", 2),
    ("(T, U)", 2),
    ("Pair", 2),
    ("Wide", 1),
    ("Cell<T>", 1),
    ("Key", 1),
    ("Outer", 2),
    ("Leaf", 1),
    ("Message", 1),
    ("Shape", 2),
    ("Chain", 1),
    ("Map<D, T>", 3),
    ("Set<D>", 2),
    ("SortedMap<O, T>", 2),
    ("SortedSet<O>", 2),
    ("Deque<T>", 2),
    ("Heap<O>", 2),
    ("Lru<D, T>", 2),
    ("Slots<T>", 2),
    ("Seq<T>", 2),
];

/// How deep the types of variables nest.
pub const DEPTH: usize = 3;

/// The types a member of `std.collections` has to be named from.
const COLLECTIONS: &[&str] = &[
    "Deque",
    "Heap",
    "Lru",
    "Slots",
    "Id",
    "SortedMap",
    "SortedSet",
];

impl Ty {
    pub fn new(head: &'static str, args: Vec<Ty>) -> Ty {
        Ty { head, args }
    }

    /// The type written as `text`.
    pub fn of(text: &'static str) -> Ty {
        let mut rest = text;
        let ty = parse(&mut rest);
        assert!(rest.is_empty(), "the type `{text}` ends at `{rest}`");
        ty
    }

    fn is_letter(&self) -> bool {
        self.head.len() == 1
    }

    pub fn is_unit(&self) -> bool {
        self.head == "()" && self.args.is_empty()
    }

    /// Whether it has `==` and `string.debug`.
    pub fn is_data(&self) -> bool {
        !matches!(self.head, "Seq" | "fn" | "Sender" | "Receiver")
            && self.args.iter().all(Ty::is_data)
    }

    pub fn is_ord(&self) -> bool {
        matches!(self.head, "Int" | "Char" | "String" | "Key")
    }

    pub fn depth(&self) -> usize {
        self.args.iter().map(Ty::depth).max().map_or(0, |d| d + 1)
    }

    /// As AGL writes it.
    pub fn text(&self) -> String {
        let args: Vec<String> = self.args.iter().map(Ty::text).collect();
        match (self.head, args.split_last()) {
            ("()", _) => format!("({})", args.join(", ")),
            ("fn", Some((ret, params))) => format!("fn({}) -> {ret}", params.join(", ")),
            (head, last) => {
                let path = if COLLECTIONS.contains(&head) {
                    "collections."
                } else {
                    ""
                };
                let args = last.map_or(String::new(), |_| format!("<{}>", args.join(", ")));
                format!("{path}{head}{args}")
            }
        }
    }

    /// Every name in it.
    pub fn heads(&self) -> Vec<&'static str> {
        let mut heads: Vec<&str> = self.args.iter().flat_map(Ty::heads).collect();
        heads.push(self.head);
        heads
    }

    /// This pattern with its letters replaced; one not bound stays.
    pub fn with(&self, binds: &Binds) -> Ty {
        if self.is_letter() {
            return binds.get(self.head).cloned().unwrap_or(self.clone());
        }
        Ty::new(self.head, self.args.iter().map(|a| a.with(binds)).collect())
    }

    /// This pattern with every letter bound, those new to `binds` to types
    /// drawn here.
    pub fn filled(&self, rng: &mut Rng, binds: &mut Binds, depth: usize) -> Ty {
        if !self.is_letter() {
            let depth = depth.saturating_sub(1);
            let args = self.args.iter().map(|a| a.filled(rng, binds, depth));
            return Ty::new(self.head, args.collect());
        }
        if let Some(ty) = binds.get(self.head) {
            return ty.clone();
        }
        let ty = random(rng, need_of(self.head), depth);
        binds.0.push((self.head, ty.clone()));
        ty
    }

    /// Whether `ty` has this pattern's shape; if so its letters are bound.
    pub fn matches(&self, ty: &Ty, binds: &mut Binds) -> bool {
        let before = binds.0.len();
        let fits = self.fits(ty, binds);
        if !fits {
            binds.0.truncate(before);
        }
        fits
    }

    fn fits(&self, ty: &Ty, binds: &mut Binds) -> bool {
        if !self.is_letter() {
            return self.head == ty.head
                && self.args.len() == ty.args.len()
                && self
                    .args
                    .iter()
                    .zip(&ty.args)
                    .all(|(p, t)| p.fits(t, binds));
        }
        if let Some(bound) = binds.get(self.head) {
            return bound == ty;
        }
        let ok = need_of(self.head).met_by(ty);
        if ok {
            binds.0.push((self.head, ty.clone()));
        }
        ok
    }
}

impl Binds {
    fn get(&self, letter: &str) -> Option<&Ty> {
        self.0.iter().find(|(l, _)| *l == letter).map(|(_, t)| t)
    }
}

fn need_of(letter: &str) -> Need {
    match letter {
        "O" => Need::Ord,
        "D" => Need::Data,
        _ => Need::Any,
    }
}

/// A type that may be used for `need`, at most `depth` deep.
pub fn random(rng: &mut Rng, need: Need, depth: usize) -> Ty {
    loop {
        // A key is drawn for its own need alone.
        let ty = drawn(rng, need, depth);
        if need.met_by(&ty) {
            return ty;
        }
    }
}

fn drawn(rng: &mut Rng, need: Need, depth: usize) -> Ty {
    let shapes: Vec<(Ty, usize)> = SHAPES
        .iter()
        .map(|(text, weight)| (Ty::of(text), *weight))
        .filter(|(ty, _)| depth > 0 || ty.args.is_empty())
        .filter(|(ty, _)| need.met_by(ty))
        .collect();
    let (shape, _) = rng.weighted(&shapes, |(_, w)| *w);
    let inner = depth.saturating_sub(1);
    let args = shape.args.iter().map(|letter| {
        let need = match need_of(letter.head) {
            Need::Any => need,
            own => own,
        };
        random(rng, need, inner)
    });
    Ty::new(shape.head, args.collect())
}

/// The type at the start of `rest`, which is left after it.
fn parse(rest: &mut &'static str) -> Ty {
    let text = rest.trim_start();
    if let Some(inside) = text.strip_prefix("fn(") {
        let mut args = list(inside, ')', rest);
        *rest = rest.trim_start().strip_prefix("->").expect("a result");
        args.push(parse(rest));
        return Ty::new("fn", args);
    }
    if let Some(inside) = text.strip_prefix('(') {
        return Ty::new("()", list(inside, ')', rest));
    }
    let end = text
        .find(|c: char| !c.is_alphanumeric())
        .unwrap_or(text.len());
    let (head, after) = text.split_at(end);
    match after.strip_prefix('<') {
        Some(inside) => Ty::new(head, list(inside, '>', rest)),
        None => {
            *rest = after;
            Ty::new(head, Vec::new())
        }
    }
}

/// The types of `inside` up to `end`, which `rest` is left after.
fn list(inside: &'static str, end: char, rest: &mut &'static str) -> Vec<Ty> {
    let mut args = Vec::new();
    *rest = inside;
    loop {
        *rest = rest.trim_start_matches([',', ' ']);
        if let Some(after) = rest.strip_prefix(end) {
            *rest = after;
            return args;
        }
        args.push(parse(rest));
    }
}
