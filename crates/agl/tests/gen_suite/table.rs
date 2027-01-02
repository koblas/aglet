//! What a generated program calls and declares, as tables: the members of
//! the standard library, the program's own types, constants and helpers.
//!
//! Kept out, since the three runs differ there by design or none can be:
//! - text past 1 GiB (HM-17) and heap limits (BK-24, MS-5): sizes are
//!   bounded;
//! - native stack overflow, which the interpreter traps otherwise (BK-11):
//!   no function calls itself;
//! - files, sockets and other resources, but for a simulated file that
//!   `read_into` reads and one that a task takes: their one owner is
//!   checked before a program runs;
//! - text of a `Float` from `libm` (SR-18): there is no `Float`;
//! - what the link refuses: an empty list whose type only the result of a
//!   call around it gives (#896; `{let T}` binds it first), and a `Sender`
//!   in a generic record;
//! - the real `Io`, whose tables draw their own seed;
//! - what a `Seq` in a tuple, a record or a table gives: a program walks
//!   it, but no variable's line shows it, for want of one short way to
//!   write each. Of a list or a table that holds one, [`partly`] shows a
//!   part.

use crate::ty::{Binds, Ty};

/// A call and the type it gives, as [`crate::render::Render::fill`] reads
/// them. Each runs in every program that picks it; its name is its tag.
pub struct Call {
    pub text: &'static str,
    pub gives: &'static str,
}

const fn call(text: &'static str, gives: &'static str) -> Call {
    Call { text, gives }
}

/// Enough items that what they take is worth a helper.
pub static SHARES: Call = call(
    "Seq.range(from: 0, to: 200).to_list().par_map({fn(Int) -> U})",
    "List<U>",
);

pub const CALLS: &[Call] = &[
    // The program's own helpers.
    call("twin({D})", "(D, D)"),
    call("same({T})", "T"),
    call("swap(a: {mut T}, b: {mut T})", "()"),
    call("either({T}, {Option<T>}, first: {Bool})", "T"),
    call("apply({fn(T) -> U}, x: {T})", "U"),
    call("{var fn(T) -> U}({T})", "U"),
    call(
        "widened({List<String>}, fail: {Bool})",
        "(List<String>, List<String>)",
    ),
    call(
        "results({T}, {Option<T>}, fail: {Bool})",
        "(List<T>, List<String>)",
    ),
    call(
        "leaves({Leaf}, {Option<Leaf>}, fail: {Bool})",
        "(List<Leaf>, List<String>)",
    ),
    // Lists.
    call("{mut List<T>}.push({T})", "()"),
    call("{mut List<T>}.pop()", "Option<T>"),
    call("{mut List<T>}.replace({i}, {T})", "Option<T>"),
    call("{mut List<T>}.update({i}, traded({T}))", "Option<T>"),
    call(
        "{mut List<List<T>>}.update({i}, longer({T}))",
        "Option<Natural>",
    ),
    call("{mut List<T>}.update_all(set_to({T}))", "()"),
    call("{mut List<List<T>>}.update_all(grown({T}))", "()"),
    call("{mut List<T>}.remove({i})", "Option<T>"),
    call("{mut List<T>}.append({few List<T>})", "()"),
    call("{var List<T>}.len()", "Natural"),
    call("{var List<T>}.get({i})", "Option<T>"),
    call("{var List<T>}.first()", "Option<T>"),
    call("{var List<T>}.last()", "Option<T>"),
    call("{var List<T>}.slice(from: {i}, to: {i})", "List<T>"),
    call("{var List<T>}.reverse()", "List<T>"),
    call("{var List<T>}.enumerate()", "List<(Natural, T)>"),
    call("{var List<T>}.zip({var List<U>})", "List<(T, U)>"),
    call("{var List<D>}.contains({D})", "Bool"),
    call("{var List<O>}.sort()", "List<O>"),
    call("{var List<T>}.seq()", "Seq<T>"),
    call("{var List<T>}.map({fn(T) -> U})", "List<U>"),
    call("{var List<T>}.filter({fn(T) -> Bool})", "List<T>"),
    call("{var List<T>}.fold({let U}, {fn(U, T) -> U})", "U"),
    call("{var List<T>}.any({fn(T) -> Bool})", "Bool"),
    call("{var List<T>}.all({fn(T) -> Bool})", "Bool"),
    call("{var List<T>}.find({fn(T) -> Bool})", "Option<T>"),
    call("{var List<T>}.sort_by({fn(T) -> O})", "List<T>"),
    call("{var List<T>}.par_map({fn(T) -> U})", "List<U>"),
    call("list.repeat({let T}, count: {nat})", "List<T>"),
    call("list.concat({var List<List<T>>})", "List<T>"),
    call("list.unzip({var List<(T, U)>})", "(List<T>, List<U>)"),
    // Text.
    call("{var String}.slice(from: {i}, to: {i})", "String"),
    call("{var String}.slice(from: 1, to: 9).compact()", "String"),
    call("{var String}.trim()", "String"),
    call("{var String}.split(\" \")", "List<String>"),
    call("{var String}.lines()", "List<String>"),
    call("{var String}.upper()", "String"),
    call("{var String}.lower()", "String"),
    call("{var String}.replace(from: \"t\", to: {String})", "String"),
    call("{var String}.contains({String})", "Bool"),
    call("{var String}.find({String})", "Option<Natural>"),
    call("{var String}.scalars()", "List<Int>"),
    call("{var String}.chars()", "List<Char>"),
    call("string.from_chars({var List<Char>})", "String"),
    // Characters.
    call("Char.of({i})", "Option<Char>"),
    call("Int({var Char})", "Int"),
    call("{var Char}.is_alphabetic()", "Bool"),
    call("{var Char}.is_uppercase()", "Bool"),
    call("{var Char}.to_digit(radix: {i})", "Option<Natural>"),
    call("{var Char}.upper()", "String"),
    call("{var Char}.lower()", "String"),
    call("{var String}.to_bytes()", "Bytes"),
    call("string.concat({var List<String>})", "String"),
    call(
        "string.join({var List<String>}, separator: \", \")",
        "String",
    ),
    // Bytes.
    call("{var Bytes}.slice(from: {i}, to: {i})", "Bytes"),
    call("{var Bytes}.compact()", "Bytes"),
    call("{var Bytes}.to_string()", "Option<String>"),
    call("{var Bytes}.len()", "Natural"),
    call("bytes.concat({var List<Bytes>})", "Bytes"),
    call("bytes.join({var List<Bytes>}, separator: {Bytes})", "Bytes"),
    call("bytes.to_hex({var Bytes})", "String"),
    call(
        "bytes.from_base64(bytes.to_base64({var Bytes}))",
        "Option<Bytes>",
    ),
    // Options.
    call("{var Option<T>}.is_some()", "Bool"),
    call("{var Option<T>}.or({T})", "T"),
    call("{var Option<T>}.map({fn(T) -> U})", "Option<U>"),
    call(
        "{var Option<T>}.and_then({fn(T) -> Option<U>})",
        "Option<U>",
    ),
    // Hash tables.
    call("{mut Map<D, T>}.insert({D}, {T})", "()"),
    call("{mut Map<D, T>}.update({D}, traded({T}))", "Option<T>"),
    call(
        "{mut Map<D, List<T>>}.update({D}, longer({T}))",
        "Option<Natural>",
    ),
    call("{mut Map<D, T>}.update_all(set_by_key({T}))", "()"),
    call("{mut Map<D, List<T>>}.update_all(grown_by_key({T}))", "()"),
    call("{mut Map<D, T>}.remove({D})", "Option<T>"),
    call("{mut Map<D, T>}.pop()", "Option<(D, T)>"),
    call("{var Map<D, T>}.get({D})", "Option<T>"),
    call("{var Map<D, T>}.has({D})", "Bool"),
    call("{var Map<D, T>}.len()", "Natural"),
    call("{var Map<D, T>}.keys()", "List<D>"),
    call("{var Map<D, T>}.values()", "List<T>"),
    call("{var Map<D, T>}.entries()", "List<(D, T)>"),
    call("{var Map<D, T>}.seq()", "Seq<(D, T)>"),
    call("{mut Set<D>}.insert({D})", "()"),
    call("{mut Set<D>}.remove({D})", "()"),
    call("{mut Set<D>}.pop()", "Option<D>"),
    call("{var Set<D>}.has({D})", "Bool"),
    call("{var Set<D>}.union({var Set<D>})", "Set<D>"),
    call("{var Set<D>}.intersect({var Set<D>})", "Set<D>"),
    call("{var Set<D>}.minus({var Set<D>})", "Set<D>"),
    call("{var Set<D>}.to_list()", "List<D>"),
    call("{var Set<D>}.seq()", "Seq<D>"),
    // Sorted tables.
    call("{mut SortedMap<O, T>}.insert({O}, {T})", "()"),
    call(
        "{mut SortedMap<O, T>}.update({O}, traded({T}))",
        "Option<T>",
    ),
    call(
        "{mut SortedMap<O, List<T>>}.update({O}, longer({T}))",
        "Option<Natural>",
    ),
    call("{mut SortedMap<O, T>}.remove({O})", "Option<T>"),
    call("{var SortedMap<O, T>}.get({O})", "Option<T>"),
    call("{var SortedMap<O, T>}.has({O})", "Bool"),
    call("{var SortedMap<O, T>}.first()", "Option<(O, T)>"),
    call("{var SortedMap<O, T>}.last()", "Option<(O, T)>"),
    call(
        "{var SortedMap<O, T>}.between(low: {O}, high: {O})",
        "Seq<(O, T)>",
    ),
    call("{var SortedMap<O, T>}.keys()", "List<O>"),
    call("{var SortedMap<O, T>}.values()", "List<T>"),
    call("{var SortedMap<O, T>}.entries()", "List<(O, T)>"),
    call("{var SortedMap<O, T>}.seq()", "Seq<(O, T)>"),
    call("{mut SortedSet<O>}.insert({O})", "()"),
    call("{mut SortedSet<O>}.remove({O})", "()"),
    call("{var SortedSet<O>}.has({O})", "Bool"),
    call("{var SortedSet<O>}.first()", "Option<O>"),
    call("{var SortedSet<O>}.last()", "Option<O>"),
    call("{var SortedSet<O>}.between(low: {O}, high: {O})", "Seq<O>"),
    call("{var SortedSet<O>}.to_list()", "List<O>"),
    call("{var SortedSet<O>}.seq()", "Seq<O>"),
    // Queues.
    call("{mut Deque<T>}.push_front({T})", "()"),
    call("{mut Deque<T>}.push_back({T})", "()"),
    call("{mut Deque<T>}.pop_front()", "Option<T>"),
    call("{mut Deque<T>}.pop_back()", "Option<T>"),
    call("{var Deque<T>}.first()", "Option<T>"),
    call("{var Deque<T>}.last()", "Option<T>"),
    call("{var Deque<T>}.seq()", "Seq<T>"),
    call("{mut Heap<O>}.push({O})", "()"),
    call("{mut Heap<O>}.pop()", "Option<O>"),
    call("{var Heap<O>}.peek()", "Option<O>"),
    call("{var Heap<O>}.seq()", "Seq<O>"),
    call("{mut Lru<D, T>}.insert({D}, {T})", "Option<(D, T)>"),
    call("{mut Lru<D, T>}.get({D})", "Option<T>"),
    call("{mut Lru<D, T>}.update({D}, traded({T}))", "Option<T>"),
    call(
        "{mut Lru<D, List<T>>}.update({D}, longer({T}))",
        "Option<Natural>",
    ),
    call("{mut Lru<D, T>}.remove({D})", "Option<T>"),
    call("{var Lru<D, T>}.peek({D})", "Option<T>"),
    call("{var Lru<D, T>}.has({D})", "Bool"),
    call("{var Lru<D, T>}.seq()", "Seq<(D, T)>"),
    call("{mut Slots<T>}.insert({T})", "Id<T>"),
    call("{mut Slots<T>}.replace({var Id<T>}, {T})", "Option<T>"),
    call(
        "{mut Slots<T>}.update({var Id<T>}, traded({T}))",
        "Option<T>",
    ),
    call(
        "{mut Slots<List<T>>}.update({var Id<List<T>>}, longer({T}))",
        "Option<Natural>",
    ),
    call("{mut Slots<T>}.remove({var Id<T>})", "Option<T>"),
    call("{var Slots<T>}.get({var Id<T>})", "Option<T>"),
    call("{var Slots<T>}.has({var Id<T>})", "Bool"),
    call("{var Slots<T>}.seq()", "Seq<(Id<T>, T)>"),
    // Sequences. Each may be walked again, and holds what it walks.
    call("{var Seq<T>}.to_list()", "List<T>"),
    call("{var Seq<T>}.limit({nat})", "Seq<T>"),
    call("{var Seq<T>}.skip({nat})", "Seq<T>"),
    call("{var Seq<T>}.enumerate()", "Seq<(Natural, T)>"),
    call("{var Seq<T>}.chunks({pos})", "Seq<List<T>>"),
    call("{var Seq<T>}.zip({var Seq<U>})", "Seq<(T, U)>"),
    call("{var Seq<T>}.chain({var Seq<T>}).limit(9)", "Seq<T>"),
    call("{var Seq<T>}.count()", "Natural"),
    call("{var Seq<T>}.first()", "Option<T>"),
    call("{var Seq<T>}.last()", "Option<T>"),
    call("{var Seq<T>}.split_first()", "Option<(T, Seq<T>)>"),
    call("{var Seq<D>}.to_set()", "Set<D>"),
    call("{var Seq<O>}.min()", "Option<O>"),
    call("{var Seq<O>}.max()", "Option<O>"),
    call("Seq.repeat({let T}).limit({nat})", "Seq<T>"),
    call("{var Seq<T>}.map({fn(T) -> U})", "Seq<U>"),
    call("{var Seq<T>}.filter({fn(T) -> Bool})", "Seq<T>"),
    call("{var Seq<T>}.filter_map({fn(T) -> Option<U>})", "Seq<U>"),
    call(
        "{var Seq<T>}.flat_map({fn(T) -> Seq<U>}).limit(5)",
        "Seq<U>",
    ),
    call("{var Seq<T>}.keep_while({fn(T) -> Bool})", "Seq<T>"),
    call("{var Seq<T>}.skip_while({fn(T) -> Bool})", "Seq<T>"),
    call("{var Seq<T>}.find({fn(T) -> Bool})", "Option<T>"),
    call("{var Seq<T>}.any({fn(T) -> Bool})", "Bool"),
    call("{var Seq<T>}.all({fn(T) -> Bool})", "Bool"),
    call("{var Seq<T>}.fold({let U}, {fn(U, T) -> U})", "U"),
    call(
        "Seq.unfold({Int}, {fn(Int) -> Option<(T, Int)>}).limit(3)",
        "Seq<T>",
    ),
];

/// The calls a program may make, those `given` a closure or the others.
pub fn calls(given: bool) -> Vec<&'static Call> {
    CALLS
        .iter()
        .filter(|c| c.text.contains("fn(") == given)
        .collect()
}

impl Call {
    /// `List.push` for a member of a type, else the function's name.
    pub fn tag(&self) -> String {
        let mut name = String::new();
        let mut rest = self.text;
        if let Some((hole, after)) = rest.strip_prefix('{').and_then(|t| t.split_once('}')) {
            let ty = hole.split_once(' ').map_or(hole, |(_, ty)| ty);
            name += ty.split(['<', '(']).next().unwrap_or_default();
            rest = after;
        } else if let Some((function, after)) = rest.split_once('(') {
            name += function;
            rest = after;
        }
        for member in rest.split('.').skip(1) {
            name.push('.');
            name += member.split('(').next().unwrap_or_default();
        }
        name
    }
}

/// How a `T` comes out of something that holds it.
pub const PARTS: &[(&str, &str)] = &[
    ("List<T>", ".get({i}).or({new T})"),
    ("Option<T>", ".or({new T})"),
    ("Map<D, T>", ".get({D}).or({new T})"),
    ("SortedMap<O, T>", ".get({O}).or({new T})"),
    ("Deque<T>", ".first().or({new T})"),
    ("Lru<D, T>", ".peek({D}).or({new T})"),
];

/// How to print what a table walks, since `string.debug` sorts it.
const WALKS: &[(&str, &str)] = &[
    ("Map", ".entries()"),
    ("Set", ".to_list()"),
    ("SortedMap", ".keys()"),
    ("SortedSet", ".seq().to_list()"),
    ("Deque", ".seq().to_list()"),
    ("Heap", ".seq().to_list()"),
    ("Lru", ".seq().to_list()"),
    ("Slots", ".seq().to_list()"),
    ("Seq", ".to_list()"),
];

pub fn walk(head: &str) -> Option<&'static str> {
    WALKS.iter().find(|(h, _)| *h == head).map(|(_, w)| *w)
}

/// How to print a part of a variable that holds what `string.debug` does
/// not take, `$x`. The first that fits is meant.
const PARTLY: &[(&str, &str)] = &[
    ("List<Seq<D>>", "firsts($x)"),
    ("Option<Seq<D>>", "first_of($x)"),
    ("Map<D, T>", "$x.keys()"),
    ("SortedMap<O, T>", "$x.keys()"),
    ("List<T>", "$x.len()"),
    ("Deque<T>", "$x.len()"),
    ("Lru<D, T>", "$x.len()"),
    ("Slots<T>", "$x.len()"),
];

/// What shows a part of the variable `name`, of type `ty`, if anything
/// does.
pub fn partly(ty: &Ty, name: &str) -> Option<String> {
    PARTLY
        .iter()
        .find(|(what, _)| Ty::of(what).matches(ty, &mut Binds::default()))
        .map(|(_, text)| text.replace("$x", name))
}

/// Storage with a place to use again, and two owners when one of them uses
/// it.
pub struct Reuse {
    pub tag: &'static str,
    pub ty: &'static str,
    /// What gives `$p` such a place; then it gets its second name, `$q`.
    pub before: &'static str,
    /// What each owner then does, `$p` first.
    pub after: [&'static str; 2],
}

/// Each `$v` is another value, and `$1` to `$4` are keys that differ.
pub const REUSES: &[Reuse] = &[
    Reuse {
        tag: "Slots.reused",
        ty: "Slots<D>",
        before: "let $i = $p.insert($v)\nlet _ = $p.insert($v)\nlet _ = $p.remove($i)",
        after: ["let _ = $p.insert($v)", "let _ = $q.insert($v)"],
    },
    Reuse {
        tag: "Deque.reused",
        ty: "Deque<D>",
        before: "$p.push_back($v)\n$p.push_back($v)\nlet _ = $p.pop_front()",
        after: ["$p.push_back($v)", "$q.push_back($v)"],
    },
    Reuse {
        tag: "Lru.reused",
        ty: "Lru<O, D>",
        before: "let _ = $p.insert($1, $v)\nlet _ = $p.insert($2, $v)\nlet _ = $p.remove($1)",
        after: ["let _ = $p.insert($3, $v)", "let _ = $q.insert($4, $v)"],
    },
    // The next pop of each goes on from the first one.
    Reuse {
        tag: "Set.popped",
        ty: "Set<O>",
        before: "$p.insert($1)\n$p.insert($2)\n$p.insert($3)\nlet _ = $p.pop()",
        after: ["let _ = $p.pop()", "let _ = $q.pop()"],
    },
    // A read that writes: `$1` is not the one used last.
    Reuse {
        tag: "Lru.touched",
        ty: "Lru<O, D>",
        before: "let _ = $p.insert($1, $v)\nlet _ = $p.insert($2, $v)",
        after: ["let _ = $p.get($1)", "let _ = $q.insert($3, $v)"],
    },
];

/// How a table is filled and emptied: a type, a statement that adds to
/// `$p` and one that takes away. `$k` is a key that differs with each
/// pass, `$v` a value.
pub const GROWS: &[(&str, &str, &str)] = &[
    ("List<T>", "$p.push($v)", "let _ = $p.pop()"),
    ("Map<O, T>", "$p.insert($k, $v)", "let _ = $p.remove($k)"),
    ("Set<O>", "$p.insert($k)", "$p.remove($k)"),
    ("Map<O, T>", "$p.insert($k, $v)", "let _ = $p.pop()"),
    ("Set<O>", "$p.insert($k)", "let _ = $p.pop()"),
    (
        "SortedMap<O, T>",
        "$p.insert($k, $v)",
        "let _ = $p.remove($k)",
    ),
    ("SortedSet<O>", "$p.insert($k)", "$p.remove($k)"),
    ("Deque<T>", "$p.push_back($v)", "let _ = $p.pop_front()"),
    ("Deque<T>", "$p.push_front($v)", "let _ = $p.pop_front()"),
    ("Heap<O>", "$p.push($k)", "let _ = $p.pop()"),
    (
        "Lru<O, T>",
        "let _ = $p.insert($k, $v)",
        "let _ = $p.get($k)",
    ),
];

/// What a loop walks, the pattern and the types of what it binds, and how
/// its body changes the variable it walks. `$a` and `$b` are the names.
pub const LOOPS: &[Walked] = &[
    (
        "List<T>",
        "",
        "$a",
        &["T"],
        &["$p.push($a)", "let _ = $p.pop()"],
    ),
    (
        "Set<D>",
        "",
        "$a",
        &["D"],
        &["$p.remove($a)", "$p.insert($a)", "let _ = $p.pop()"],
    ),
    (
        "Map<D, T>",
        "",
        "($a, $b)",
        &["D", "T"],
        &[
            "let _ = $p.remove($a)",
            "$p.insert($a, $b)",
            "let _ = $p.pop()",
        ],
    ),
    ("Seq<T>", "", "$a", &["T"], &["$p = $p.skip(1)"]),
    (
        "String",
        ".chars()",
        "$a",
        &["Char"],
        &["$p = f\"{$a}!\"", "$p = $p.slice(from: 1, to: 9)"],
    ),
    (
        "String",
        ".chars().enumerate()",
        "($a, $b)",
        &["Natural", "Char"],
        &["$p = f\"{$b}{$a}\"", "$p = $p.slice(from: $a, to: 9)"],
    ),
];

/// A type, the member that walks it if the loop calls one, the pattern, the
/// types it binds and the changes.
type Walked = (
    &'static str,
    &'static str,
    &'static str,
    &'static [&'static str],
    &'static [&'static str],
);

/// What takes one item from the end of a queue.
pub const TAKES: &[(&str, &str)] = &[
    ("List<T>", "pop"),
    ("Deque<T>", "pop_front"),
    ("Heap<O>", "pop"),
];

/// A type the program declares: a record when it has one constructor, of
/// its own name.
struct Named {
    name: &'static str,
    params: &'static [&'static str],
    makes: &'static [Make],
}

/// A constructor and its fields.
pub type Make = (&'static str, &'static [(&'static str, &'static str)]);

const TYPES: &[Named] = &[
    Named {
        name: "Stop",
        params: &[],
        makes: &[("Stop", &[("why", "List<String>")])],
    },
    Named {
        name: "Pair",
        params: &[],
        makes: &[(
            "Pair",
            &[("n", "Int"), ("name", "String"), ("items", "List<Int>")],
        )],
    },
    Named {
        name: "Wide",
        params: &[],
        makes: &[(
            "Wide",
            &[
                ("pair", "Pair"),
                ("rows", "List<List<String>>"),
                ("seen", "Map<Int, String>"),
                ("data", "Bytes"),
            ],
        )],
    },
    Named {
        name: "Cell",
        params: &["T"],
        makes: &[("Cell", &[("now", "T"), ("old", "Option<T>")])],
    },
    Named {
        name: "Key",
        params: &[],
        makes: &[("Key", &[("n", "Int"), ("s", "String")])],
    },
    // Recursive through each other: a `Mid` and a `Leaf` are boxes.
    Named {
        name: "Outer",
        params: &[],
        makes: &[("Outer", &[("mid", "Mid"), ("note", "String")])],
    },
    Named {
        name: "Mid",
        params: &[],
        makes: &[("Mid", &[("leaf", "Leaf"), ("label", "String")])],
    },
    Named {
        name: "Leaf",
        params: &[],
        makes: &[(
            "Leaf",
            &[("back", "Option<Outer>"), ("row", "List<String>")],
        )],
    },
    Named {
        name: "Message",
        params: &[],
        makes: &[
            ("Empty", &[]),
            ("Text", &[("s", "String")]),
            ("Both", &[("xs", "List<String>"), ("k", "Int")]),
        ],
    },
    Named {
        name: "Shape",
        params: &[],
        makes: &[
            ("Dot", &[]),
            ("Line", &[("items", "List<Int>")]),
            ("Pack", &[("parts", "List<Shape>"), ("name", "String")]),
        ],
    },
    Named {
        name: "Chain",
        params: &[],
        makes: &[
            ("End", &[]),
            ("Link", &[("item", "String"), ("rest", "Chain")]),
        ],
    },
];

/// The types that may hold another value of themselves.
const RECURSIVE: &[&str] = &["Outer", "Mid", "Leaf", "Shape", "Chain"];

/// The constructors of the program's own type `ty`, each with its fields.
pub fn makes(ty: &Ty) -> Vec<(&'static str, Vec<(&'static str, Ty)>)> {
    let Some(named) = TYPES.iter().find(|t| t.name == ty.head) else {
        return Vec::new();
    };
    let mut binds = Binds::default();
    for (letter, arg) in named.params.iter().zip(&ty.args) {
        Ty::of(letter).matches(arg, &mut binds);
    }
    let made = named.makes.iter().map(|(name, fields)| {
        let fields = fields.iter().map(|(f, t)| (*f, Ty::of(t).with(&binds)));
        (*name, fields.collect())
    });
    made.collect()
}

/// The fields of a record type.
pub fn fields(ty: &Ty) -> Vec<(&'static str, Ty)> {
    let mut makes = makes(ty);
    match makes.pop() {
        Some((_, fields)) if makes.is_empty() => fields,
        _ => Vec::new(),
    }
}

/// Whether a value of the type may hold another of its type.
pub fn recursive(ty: &Ty) -> bool {
    ty.heads().iter().any(|h| RECURSIVE.contains(h))
}

impl Named {
    fn written(&self) -> String {
        let fields = |fields: &[(&str, &str)]| -> String {
            let all: Vec<String> = fields.iter().map(|(f, t)| format!("{f}: {t}")).collect();
            all.join(", ")
        };
        let params = match self.params {
            [] => String::new(),
            params => format!("<{}>", params.join(", ")),
        };
        let body: String = match self.makes {
            [(_, only)] => format!("{{ {} }}", fields(only)),
            many => many
                .iter()
                .map(|(name, inside)| match inside.len() {
                    0 => format!("\n  | {name}"),
                    _ => format!("\n  | {name}({})", fields(inside)),
                })
                .collect(),
        };
        format!("type {}{params} = {body}\n", self.name)
    }
}

/// Constants of the module, which every body may read: storage that no
/// count keeps.
pub const CONSTANTS: &[(&str, &str)] = &[
    ("stored", "List<String>"),
    ("rows", "List<List<Int>>"),
    ("table", "Map<Int, List<String>>"),
    ("outer", "Outer"),
    ("letters", "List<Char>"),
];

/// What else a program may declare. All of it is written out only where it
/// is named.
const DECLARATIONS: &[(&str, &str)] = &[
    ("base", "let base: Int = 21\n"),
    (
        "stored",
        "let stored: List<String> = [f\"stored {base}\", \"literal\"]\n",
    ),
    (
        "letters",
        "let letters: List<Char> = ['a', 'é', '𝄞', '\\n']\n",
    ),
    ("rows", "let rows: List<List<Int>> = [[base, 1], [], [2]]\n"),
    (
        "table",
        "let table: Map<Int, List<String>> = Map.from([(1, [\"literal\"]), (3, stored)])\n",
    ),
    (
        "outer",
        "let outer: Outer = Outer(
  mid: Mid(leaf: Leaf(back: None, row: stored), label: f\"label {base}\"),
  note: \"literal\",
)
",
    ),
    (
        "Key",
        "impl Ord for Key

fn Key.cmp(self, other: Key) -> Ordering {
  if self.n < other.n {
    return Less
  }
  if self.n > other.n {
    return Greater
  }
  return self.s.cmp(other.s)
}
",
    ),
    // Recursive through a `Result`, whose `Ok` is then a box. No variable has
    // such a type, since nothing that holds a `Result` may be discarded.
    (
        "Attempt",
        "type Attempt = { last: Result<Attempt, Stop>, row: List<String> }\n",
    ),
    ("Late", "type Late = { by: Int, note: String }\n"),
    (
        "attempt",
        "fn attempt(row: List<String>; fail: Bool) -> Result<Attempt, Stop> {
  if fail {
    return Err(Stop(row))
  }
  return Ok(Attempt(last: Err(Stop(row)), row: row))
}
",
    ),
    (
        "widened",
        "fn widened(row: List<String>; fail: Bool) -> (List<String>, List<String>) {
  let last = attempt(row, fail: fail)
  let wide: Result<Attempt, Stop | Late> = last
  let made: Result<Attempt, Stop | Late> = attempt(row, fail: fail)
  let kept = match last {
    Ok(a) => a.row,
    Err(e) => e.why,
  }
  if wide != made {
    return (kept, [])
  }
  return match made {
    Ok(a) => (kept, a.row),
    Err(Stop(_)) => (kept, row),
    Err(Late(by: _, note: _)) => (kept, row),
  }
}
",
    ),
    (
        "results",
        "fn results<T>(x: T, y: Option<T>; fail: Bool) -> (List<T>, List<String>) {
  let first = risky(x, fail: fail)
  var all = [match first {
    Ok(v) => v,
    Err(Stop(_)) => x,
  }]
  var why: List<String> = []
  let twice = first.map(fn(v) { [v, v] })
  let next = first.and_then(fn(v) {
    let _ = v
    return y.ok_or(Stop([\"none\"]))
  })
  let named = first.map_err(fn(e) { e.why })
  match first {
    Ok(v) => all.push(v),
    Err(Stop(_)) => {},
  }
  match twice {
    Ok(vs) => all.append(vs),
    Err(e) => why.append(e.why),
  }
  match next {
    Ok(v) => all.push(v),
    Err(e) => why.append(e.why),
  }
  match named {
    Ok(v) => all.push(v),
    Err(e) => why.append(e),
  }
  return (all, why)
}
",
    ),
    // The same, of boxes.
    (
        "leaves",
        "fn leaves(x: Leaf, y: Option<Leaf>; fail: Bool) -> (List<Leaf>, List<String>) {
  results(x, y, fail: fail)
}
",
    ),
    (
        "firsts",
        "fn firsts<T>(all: List<Seq<T>>) -> List<List<T>> {
  all.slice(from: 0, to: 4).map(fn(x) { x.limit(4).to_list() })
}
",
    ),
    (
        "first_of",
        "fn first_of<T>(held: Option<Seq<T>>) -> Option<List<T>> {
  held.map(fn(x) { x.limit(4).to_list() })
}
",
    ),
    ("twin", "fn twin<T: Data>(x: T) -> (T, T) {\n(x, x)\n}\n"),
    ("same", "fn same<T>(x: T) -> T {\nx\n}\n"),
    (
        "swap",
        "fn swap<T>(; a: mut T, b: mut T) {
  let was = a
  a = b
  b = was
}
",
    ),
    // Bodies of an `update`: one puts another item in place, and one adds
    // to the item where it is.
    (
        "traded",
        "fn traded<T>(next: T) -> fn(mut T) -> T {
  fn(mut item: T) {
    let was = item
    item = next
    return was
  }
}
",
    ),
    (
        "longer",
        "fn longer<T>(next: T) -> fn(mut List<T>) -> Natural {
  fn(mut item: List<T>) {
    item.push(next)
    return item.len()
  }
}
",
    ),
    // Bodies of an `update_all`, as the two above; those for a `Map` keep
    // no key.
    (
        "set_to",
        "fn set_to<T>(next: T) -> fn(mut T) -> () {
  fn(mut item: T) {
    item = next
  }
}
",
    ),
    (
        "grown",
        "fn grown<T>(next: T) -> fn(mut List<T>) -> () {
  fn(mut item: List<T>) {
    item.push(next)
  }
}
",
    ),
    (
        "set_by_key",
        "fn set_by_key<K, T>(next: T) -> fn(K, mut T) -> () {
  fn(_key: K, mut item: T) {
    item = next
  }
}
",
    ),
    (
        "grown_by_key",
        "fn grown_by_key<K, T>(next: T) -> fn(K, mut List<T>) -> () {
  fn(_key: K, mut item: List<T>) {
    item.push(next)
  }
}
",
    ),
    (
        "either",
        "fn either<T>(x: T, y: Option<T>; first: Bool) -> T {
  if first {
    return x
  }
  return y.or(x)
}
",
    ),
    (
        "apply",
        "fn apply<T, U>(f: fn(T) -> U; x: T) -> U {\nf(x)\n}\n",
    ),
    ("reads", "fn reads<T>(x: T) -> Bool {\ntrue\n}\n"),
    (
        "risky",
        "fn risky<T>(x: T; fail: Bool) -> Result<T, Stop> {
  if fail {
    return Err(Stop([\"risky\"]))
  }
  return Ok(x)
}
",
    ),
    (
        "traps",
        "fn traps<T>(x: T; when: Bool) -> T {
  assert !when, \"planned\"
  return x
}
",
    ),
    (
        "seq_of",
        "fn seq_of<T>(items: List<T>) -> Seq<T> {\nitems.seq()\n}\n",
    ),
    (
        "lru_of",
        "fn lru_of<K: Data, V>(pairs: List<(K, V)>) -> collections.Lru<K, V> {
  var made: collections.Lru<K, V> = collections.Lru.sized(3)
  for (k, v) in pairs {
    let _ = made.insert(k, v)
  }
  return made
}
",
    ),
    (
        "slots_of",
        "fn slots_of<T>(items: List<T>) -> collections.Slots<T> {
  var made: collections.Slots<T> = collections.Slots.empty()
  for item in items {
    let _ = made.insert(item)
  }
  return made
}
",
    ),
    (
        "Held",
        "type Held = { tx: Sender<List<String>>, note: String }\n",
    ),
    (
        "opened",
        "fn opened<T: Data>(io: Io, ends: mut List<Sender<T>>) -> Receiver<T> {
  let (tx, rx) = task.channel<T>(io, capacity: 1)
  ends.push(tx)
  ends.push(tx)
  return rx
}
",
    ),
    // Keyed items that each hold the `Sender`s of a channel of their own.
    (
        "keyed",
        "fn keyed<T: Data>(io: Io, ends: mut List<Receiver<T>>; many: Int)
  -> List<(Int, List<Sender<T>>)>
{
  var made: List<(Int, List<Sender<T>>)> = []
  for i in 0..<many {
    var held: List<Sender<T>> = []
    ends.push(opened(io, mut held))
    made.push((i, held))
  }
  return made
}
",
    ),
    // Which channels have closed. The deadline ends the wait for one that
    // has not.
    (
        "shut",
        "fn shut<T: Data>(io: Io, ends: List<Receiver<T>>) -> List<Bool> {
  var out: List<Bool> = []
  for rx in ends {
    out.push(match io.within(time.ms(1), fn(t) { rx.recv(t) }) {
      Finished(Ok(None)) => true,
      Finished(Ok(Some(_))) => false,
      Finished(Err(Cancelled)) => false,
      TimedOut => false,
    })
  }
  return out
}
",
    ),
    (
        "refilled",
        "fn refilled(io: Io, buffer: mut Bytes; text: String, max: Positive)
  -> Result<Int, stream.Error | fs.Error | Cancelled>
{
  io.fs.write_string(\"f\", content: text)?
  let file = io.fs.open(\"f\")?
  var all = 0
  while let Some(count) = file.read_into(mut buffer, max: max)? {
    all = all + count
  }
  return Ok(all)
}
",
    ),
    (
        "taken",
        "fn taken(io: Io; text: String) -> Result<Bytes, stream.Error | fs.Error | Cancelled> {
  io.fs.write_string(\"g\", content: text)?
  let file = io.fs.open(\"g\")?
  return io.group(fn(g) -> Result<Bytes, stream.Error | fs.Error | Cancelled> {
    let reader = g.spawn(fn(t) -> Result<Bytes, stream.Error | fs.Error | Cancelled> {
      let bytes = file.read_all(max: 100)
      t.checkpoint()?
      return bytes
    })
    return reader.join()
  })
}
",
    ),
    (
        "id_of",
        "fn id_of<T>(item: T) -> collections.Id<T> {
  var made: collections.Slots<T> = collections.Slots.empty()
  return made.insert(item)
}
",
    ),
];

/// The modules a program may name.
const MODULES: &[&str] = &[
    "bytes",
    "collections",
    "fs",
    "list",
    "stream",
    "string",
    "task",
    "time",
];

pub const MAIN: &str = "
pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  match run(io, args.len()) {
    Ok(_) => io.console.print(\"#done\")?,
    Err(e) => io.console.print(f\"#failed {string.debug(e)}\")?,
  }
  return Ok(())
}
";

/// `text` with the module line, the imports and the declarations it names.
pub fn with_declarations(text: &str) -> String {
    let mut text = text.to_string();
    let types = TYPES.iter().map(|t| (t.name, t.written()));
    let others = DECLARATIONS.iter().map(|(n, t)| (*n, (*t).to_string()));
    let mut left: Vec<(&str, String)> = types.chain(others).collect();
    // One may name another, so each brings its own search.
    while let Some(at) = left.iter().position(|(name, _)| names(&text, name)) {
        let (name, written) = left.swap_remove(at);
        text = format!("\n{written}{text}");
        // A type's own functions follow it.
        while let Some(more) = left.iter().position(|(n, _)| *n == name) {
            text = format!("\n{}{text}", left.swap_remove(more).1);
        }
    }
    let imports: String = MODULES
        .iter()
        .filter(|m| names(&text, &format!("{m}.")))
        .map(|m| format!("import std.{m}\n"))
        .collect();
    format!("module app\n\n{imports}{text}")
}

/// Whether `text` has the word `word`, not as the member of something.
fn names(text: &str, word: &str) -> bool {
    let part = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(word).any(|(at, _)| {
        let (before, after) = text.split_at(at);
        let after = after.strip_prefix(word).unwrap_or_default();
        !before.ends_with(|c: char| part(c) || c == '.')
            && (word.ends_with('.') || !after.starts_with(part))
    })
}
