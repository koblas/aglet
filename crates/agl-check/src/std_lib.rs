//! What the checker knows of the standard library (spec section 13, and
//! section 11 for `std.task`): the names each module exports. The
//! signatures of the pure modules are in `types::std_sigs`.

/// One std module's exports. Every export is `pub`.
pub(crate) struct StdModule {
    pub(crate) name: &'static str,
    /// `false` when the spec gives no listing: any member is accepted.
    pub(crate) closed: bool,
    pub(crate) values: &'static [&'static str],
    /// Types, and whether each is `opaque`.
    pub(crate) types: &'static [(&'static str, bool)],
    /// Constructors with their field counts: variants, records and
    /// newtypes of types that are not opaque, so every one is exported.
    pub(crate) ctors: &'static [(&'static str, usize)],
}

const fn open(name: &'static str) -> StdModule {
    StdModule {
        name,
        closed: false,
        values: &[],
        types: &[],
        ctors: &[],
    }
}

/// The modules of spec section 13.
pub(crate) const MODULES: &[StdModule] = &[
    StdModule {
        name: "string",
        closed: true,
        values: &["concat", "from_chars", "join", "debug"],
        types: &[],
        ctors: &[],
    },
    StdModule {
        name: "list",
        closed: true,
        values: &["repeat", "concat", "unzip"],
        types: &[],
        ctors: &[],
    },
    StdModule {
        name: "math",
        closed: true,
        values: &[
            "pi", "e", "inf", "nan", "sin", "cos", "tan", "asin", "acos", "atan", "atan2", "exp",
            "ln", "log2", "log10", "hypot", "gcd", "lcm",
        ],
        types: &[],
        ctors: &[],
    },
    StdModule {
        name: "bytes",
        closed: true,
        values: &[
            "concat",
            "join",
            "to_hex",
            "from_hex",
            "to_base64",
            "from_base64",
        ],
        types: &[],
        ctors: &[],
    },
    StdModule {
        name: "time",
        closed: true,
        values: &[
            "ns",
            "us",
            "ms",
            "seconds",
            "minutes",
            "hours",
            "parse_rfc3339",
        ],
        types: &[("Duration", true), ("Instant", true)],
        ctors: &[],
    },
    StdModule {
        name: "json",
        closed: true,
        values: &["parse", "encode", "decode"],
        types: &[("Value", false), ("Error", false)],
        ctors: &[
            ("Null", 0),
            ("Boolean", 1),
            ("Number", 1),
            ("Text", 1),
            ("Array", 1),
            ("Object", 1),
            ("Error", 2),
        ],
    },
    StdModule {
        name: "task",
        closed: true,
        values: &["channel", "locked", "each"],
        // `Sender` and `Receiver` are prelude types (DOC-SPEC 3, decision
        // SL-31); `Locked` lives here.
        types: &[("Closed", false), ("Locked", true)],
        ctors: &[("Closed", 0)],
    },
    StdModule {
        name: "stream",
        closed: true,
        values: &["memory"],
        // `Source` and `Sink` are interfaces (decision SL-28).
        types: &[
            ("Source", false),
            ("Sink", false),
            ("Error", false),
            ("Reader", true),
            ("Writer", true),
            ("Boxed", true),
            ("Memory", true),
        ],
        ctors: &[("File", 1), ("Net", 1), ("Ended", 0), ("Failed", 1)],
    },
    StdModule {
        name: "fs",
        closed: true,
        values: &[],
        types: &[("File", true), ("Error", false), ("Entry", false)],
        ctors: &[
            ("NotFound", 1),
            ("Denied", 1),
            ("Exists", 1),
            ("Failed", 1),
            ("Entry", 4),
        ],
    },
    StdModule {
        name: "net",
        closed: true,
        values: &["serve"],
        types: &[
            ("Conn", true),
            ("Listener", true),
            ("Incoming", true),
            ("Outgoing", true),
            ("Port", false),
            ("Error", false),
        ],
        ctors: &[
            ("Refused", 0),
            ("Unreachable", 0),
            ("Reset", 0),
            ("Denied", 1),
            ("Failed", 1),
        ],
    },
    StdModule {
        name: "http",
        closed: true,
        values: &[
            "send",
            "get",
            "serve",
            "text",
            "json",
            "fetch",
            "upload",
            "serve_streams",
        ],
        types: &[
            ("Method", false),
            ("Status", false),
            ("Request", false),
            ("Response", false),
            ("Error", false),
            ("ResponseHead", false),
            ("Body", true),
            ("Responder", true),
        ],
        ctors: &[
            ("Get", 0),
            ("Post", 0),
            ("Put", 0),
            ("Patch", 0),
            ("Delete", 0),
            ("Head", 0),
            ("Options", 0),
            ("Request", 4),
            ("Response", 3),
            ("ResponseHead", 2),
            ("BadUrl", 1),
            ("Connect", 1),
            ("Protocol", 1),
        ],
    },
    StdModule {
        name: "proc",
        closed: true,
        values: &[],
        types: &[("Output", false), ("Error", false)],
        ctors: &[("Output", 3), ("NotFound", 1), ("Denied", 1), ("Failed", 1)],
    },
    StdModule {
        name: "testing",
        closed: true,
        values: &[
            "file",
            "host",
            "program",
            "env",
            "stdin",
            "stdin_failure",
            "advance",
            "log_lines",
            "printed",
            "stand_in",
            "handle",
            "platform",
        ],
        types: &[],
        ctors: &[],
    },
    StdModule {
        name: "env",
        closed: true,
        values: &[],
        types: &[("Platform", false), ("Os", false), ("Arch", false)],
        ctors: &[
            ("Platform", 2),
            ("Linux", 0),
            ("MacOs", 0),
            ("Windows", 0),
            ("X64", 0),
            ("Arm64", 0),
        ],
    },
    StdModule {
        name: "rand",
        closed: true,
        values: &[],
        // `Secure` holds the `Rand` capability; `Seeded` is Data (design 040).
        types: &[("Secure", true), ("Seeded", true)],
        ctors: &[],
    },
    StdModule {
        name: "collections",
        closed: true,
        values: &[],
        types: &[
            ("Slots", true),
            ("Id", true),
            ("Deque", true),
            ("Heap", true),
            ("Lru", true),
            ("SortedMap", true),
            ("SortedSet", true),
        ],
        ctors: &[],
    },
    open("service"),
    // Open: its functions are not listed (STD-1). `Statement` is the type
    // a SQL statement has (decision T-17, design 014).
    StdModule {
        name: "sql",
        closed: false,
        values: &[],
        types: &[("Statement", true)],
        ctors: &[],
    },
    StdModule {
        name: "c",
        closed: true,
        values: &[],
        // The sized integers are the prelude's (decision N-31); `std.c` adds
        // only what the prelude lacks.
        types: &[("Size", false), ("Str", true)],
        // `Size` is a newtype, built as `c.Size(n)` (DOC-SPEC 4).
        ctors: &[("Size", 1)],
    },
];

/// The std types that hold a capability, so are second-class and never
/// `Data` (DOC-SPEC 8 and 13), each with the capability it holds, which
/// `agl api` lists on `reaches`: `rand.Secure` holds `Rand` (design 040).
pub(crate) const STD_SECOND_CLASS: &[(&str, &str, &str)] = &[("rand", "Secure", "Rand")];

/// The capability std type `module.name` holds, when it holds one.
pub(crate) fn holds_capability(module: &str, name: &str) -> Option<&'static str> {
    STD_SECOND_CLASS
        .iter()
        .find(|(m, n, _)| *m == module && *n == name)
        .map(|(_, _, c)| *c)
}

pub(crate) fn module(name: &str) -> Option<&'static StdModule> {
    MODULES.iter().find(|m| m.name == name)
}

/// The capability types of spec section 8: the one list of them. `Task`
/// is second-class too, and `Test` is a capability only tests have.
pub(crate) const CAPABILITIES: &[&str] = &[
    "Io",
    "Clock",
    "Net",
    "NetConnect",
    "NetListen",
    "Fs",
    "FsRead",
    "FsAdd",
    "Rand",
    "Env",
    "Proc",
    "Console",
    "ConsolePrint",
    "Log",
    "Foreign",
    "Group",
    "TaskScope",
];

/// One kind of act that a capability allows, as `agl oracle-diff` compares
/// what two revisions of a package reach (design 1101).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Grant {
    Connect,
    Listen,
    ReadFiles,
    AddFiles,
    /// Replacing, renaming and removing files: what only `Fs` allows.
    ChangeFiles,
    Rand,
    Env,
    Proc,
    Print,
    /// Reading standard input: what only `Console` allows.
    ReadInput,
    CallC,
}

/// What each of [`CAPABILITIES`] allows. `Clock`, `Log` and `TaskScope`
/// allow nothing that a widened access lists (spec section 3), and a
/// `Group` allows what its type argument does.
const GRANTS: &[(&str, &[Grant])] = &[
    (
        "Io",
        &[
            Grant::Connect,
            Grant::Listen,
            Grant::ReadFiles,
            Grant::AddFiles,
            Grant::ChangeFiles,
            Grant::Rand,
            Grant::Env,
            Grant::Proc,
            Grant::Print,
            Grant::ReadInput,
            Grant::CallC,
        ],
    ),
    ("Clock", &[]),
    ("Net", &[Grant::Connect, Grant::Listen]),
    ("NetConnect", &[Grant::Connect]),
    ("NetListen", &[Grant::Listen]),
    (
        "Fs",
        &[Grant::ReadFiles, Grant::AddFiles, Grant::ChangeFiles],
    ),
    ("FsRead", &[Grant::ReadFiles]),
    ("FsAdd", &[Grant::AddFiles]),
    ("Rand", &[Grant::Rand]),
    ("Env", &[Grant::Env]),
    ("Proc", &[Grant::Proc]),
    ("Console", &[Grant::Print, Grant::ReadInput]),
    ("ConsolePrint", &[Grant::Print]),
    ("Log", &[]),
    ("Foreign", &[Grant::CallC]),
    ("Group", &[]),
    ("TaskScope", &[]),
];

/// What prelude capability `name` allows; `None` for any other type.
pub(crate) fn grants(name: &str) -> Option<&'static [Grant]> {
    GRANTS.iter().find(|(c, _)| *c == name).map(|(_, g)| *g)
}

/// The capabilities that hold what several others do, so that none is a
/// part of a capability type (spec section 8).
const WHOLE_SETS: &[&str] = &["Io", "Group", "TaskScope"];

/// Whether prelude type `name` may be a capability type's part.
pub(crate) fn may_be_part(name: &str) -> bool {
    CAPABILITIES.contains(&name) && !WHOLE_SETS.contains(&name)
}

/// The owner, in a std listing, of the members of `Io`, `TaskScope` and
/// every capability type, and the name of the type parameter that stands
/// for the one the caller passes (spec section 11).
pub(crate) const CALLER: &str = "C";

/// The calls of spec section 8's "Narrowing" that give a narrower type:
/// the wide capability, the call, and what it gives.
pub(crate) const NARROWER: &[(&str, &str, &str)] = &[
    ("Fs", "read_only", "FsRead"),
    ("Fs", "add_only", "FsAdd"),
    ("Net", "connect_only", "NetConnect"),
    ("Net", "listen_only", "NetListen"),
    ("Console", "print_only", "ConsolePrint"),
];

/// The calls of that table that limit the values and keep the type, by
/// the wide capability.
pub(crate) const LIMITING: &[(&str, &str)] = &[("Fs", "dir"), ("Net", "only"), ("Proc", "only")];

/// The call of spec section 8's "Narrowing" that std member `owner.name`
/// is, by the wide capability: `("Fs", "dir")` for `FsRead.dir` too.
pub(crate) fn narrowing(owner: &str, name: &str) -> Option<(&'static str, &'static str)> {
    let wide = wide_owner(owner);
    (NARROWER.iter().map(|(w, call, _)| (*w, *call)))
        .chain(LIMITING.iter().copied())
        .find(|(w, call)| *w == wide && *call == name)
}

/// The owner whose members `owner`'s run as: the wide capability of a
/// narrower one, as `Fs.stat` for `FsRead.stat`, `Io` for [`CALLER`],
/// else `owner` itself.
pub(crate) fn wide_owner(owner: &str) -> &str {
    if owner == CALLER {
        return "Io";
    }
    NARROWER
        .iter()
        .find(|(_, _, narrow)| *narrow == owner)
        .map_or(owner, |(wide, _, _)| wide)
}

/// The call that narrows capability `wide` to `narrow`, when there is one.
pub(crate) fn narrowing_call(wide: &str, narrow: &str) -> Option<&'static str> {
    NARROWER
        .iter()
        .find(|(w, _, n)| *w == wide && *n == narrow)
        .map(|(_, call, _)| *call)
}

/// Every type of the prelude (spec section 3), its interfaces included.
/// Each is in scope everywhere and cannot be redefined.
pub(crate) fn prelude_types() -> impl Iterator<Item = &'static str> {
    OTHER_PRELUDE_TYPES.iter().chain(CAPABILITIES).copied()
}

/// The prelude type named `name`.
pub(crate) fn prelude_type(name: &str) -> Option<&'static str> {
    prelude_types().find(|t| *t == name)
}

/// The prelude types that are no capability.
const OTHER_PRELUDE_TYPES: &[&str] = &[
    "Int",
    "Int8",
    "Int16",
    "Int32",
    "UInt8",
    "UInt16",
    "UInt32",
    "UInt64",
    "Float",
    "Float32",
    "Bool",
    "Char",
    "String",
    "Bytes",
    "Natural",
    "Positive",
    "Byte",
    "List",
    "Map",
    "Set",
    "Option",
    "Result",
    "Ordering",
    "Never",
    "Cancelled",
    "Timed",
    "Trap",
    "TrapKind",
    "Test",
    "Task",
    "Sender",
    "Receiver",
    "Seq",
    "Data",
    "Json",
    "Show",
    "Ord",
    "Add",
    "Sub",
    "Mul",
];

/// The prelude refinements of `Int` (spec section 13).
pub(crate) const PRELUDE_REFINEMENTS: &[&str] = &["Natural", "Positive", "Byte"];

/// The prelude sums, each with its first variant and whether that variant
/// has fields: a sum used as a value names one (design 013).
pub(crate) const PRELUDE_SUMS: &[(&str, &str, bool)] = &[
    ("Option", "Some", true),
    ("Result", "Ok", true),
    ("Ordering", "Less", false),
    ("TrapKind", "Assertion", false),
    ("Timed", "Finished", true),
];

/// The interfaces std modules declare (decision SL-28). `MODULES` lists
/// each among its module's types too.
pub(crate) const STD_INTERFACES: &[(&str, &str)] = &[("stream", "Source"), ("stream", "Sink")];

/// The prelude interfaces.
pub(crate) const PRELUDE_INTERFACES: &[&str] =
    &["Data", "Json", "Show", "Ord", "Add", "Sub", "Mul"];

/// Prelude constructors and their field counts, `TrapKind`'s variants
/// included (decision N-24). The record `Trap` is a constructor; the
/// refinements `Natural`, `Positive` and `Byte` are not.
pub(crate) const PRELUDE_CTORS: &[(&str, usize)] = &[
    ("Some", 1),
    ("None", 0),
    ("Ok", 1),
    ("Err", 1),
    ("Less", 0),
    ("Equal", 0),
    ("Greater", 0),
    ("Cancelled", 0),
    ("Finished", 1),
    ("TimedOut", 0),
    ("Trap", 4),
    ("Assertion", 0),
    ("Contract", 0),
    ("Todo", 0),
    ("OutOfMemory", 0),
    ("StackOverflow", 0),
    ("Overflow", 0),
];

/// Every name of the prelude list, for E0196.
pub(crate) fn in_prelude(name: &str) -> bool {
    prelude_type(name).is_some() || PRELUDE_CTORS.iter().any(|(n, _)| *n == name)
}

pub(crate) fn prelude_ctor(name: &str) -> Option<usize> {
    PRELUDE_CTORS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|&(_, k)| k)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn unique<'a>(names: impl Iterator<Item = &'a str>) -> bool {
        let mut seen = HashSet::new();
        names.into_iter().all(|n| seen.insert(n))
    }

    #[test]
    fn module_names_and_members_are_unique() {
        assert!(unique(MODULES.iter().map(|m| m.name)));
        for m in MODULES {
            assert!(unique(m.values.iter().copied()), "{}", m.name);
            assert!(unique(m.types.iter().map(|t| t.0)), "{}", m.name);
            assert!(unique(m.ctors.iter().map(|c| c.0)), "{}", m.name);
        }
    }

    #[test]
    fn open_modules_list_no_values_or_constructors() {
        for m in MODULES.iter().filter(|m| !m.closed) {
            assert!(m.values.is_empty() && m.ctors.is_empty(), "{}", m.name);
        }
    }

    #[test]
    fn an_opaque_type_has_no_constructor() {
        for m in MODULES {
            for (t, opaque) in m.types {
                if *opaque {
                    assert!(m.ctors.iter().all(|(c, _)| c != t), "{}.{t}", m.name);
                }
            }
        }
    }

    /// Design 013: each prelude type with no constructor of its name is
    /// classified on purpose, so a type used as a value says how to make
    /// one. Every sum's first variant is a prelude constructor.
    #[test]
    fn prelude_types_are_classified() {
        let handles = [
            "Bool", "String", "Bytes", "List", "Map", "Set", "Never", "Test", "Task", "Sender",
            "Receiver", "Seq", "Char",
        ];
        for t in prelude_types() {
            let numeric =
                crate::types::Prim::from_name(t).is_some_and(|p| p.is_int() || p.is_float());
            let kinds = [
                PRELUDE_REFINEMENTS.contains(&t),
                PRELUDE_SUMS.iter().any(|s| s.0 == t),
                PRELUDE_INTERFACES.contains(&t),
                numeric,
                CAPABILITIES.contains(&t),
                handles.contains(&t),
                prelude_ctor(t).is_some(),
            ];
            assert_eq!(kinds.iter().filter(|k| **k).count(), 1, "{t}");
        }
        for (sum, first, fields) in PRELUDE_SUMS {
            assert!(prelude_type(sum).is_some(), "{sum}");
            assert_eq!(
                prelude_ctor(first).map(|k| k > 0),
                Some(*fields),
                "{sum}.{first}"
            );
        }
    }

    #[test]
    fn grants_follow_the_capability_table() {
        let of = |name: &str| grants(name).expect("listed");
        assert!(GRANTS.iter().map(|(c, _)| c).eq(CAPABILITIES));
        for (c, held) in GRANTS {
            assert!(held.iter().all(|g| of("Io").contains(g)), "{c}");
        }
        for g in of("Io") {
            let parts = GRANTS.iter().filter(|(c, _)| may_be_part(c));
            assert!(parts.into_iter().any(|(_, held)| held.contains(g)), "{g:?}");
        }
        for (wide, _, narrow) in NARROWER {
            assert!(of(narrow).iter().all(|g| of(wide).contains(g)), "{narrow}");
            assert!(of(narrow).len() < of(wide).len(), "{narrow}");
        }
    }

    #[test]
    fn a_narrowing_call_goes_by_its_wide_capability() {
        assert_eq!(narrowing("FsRead", "dir"), Some(("Fs", "dir")));
        assert_eq!(narrowing("NetListen", "only"), Some(("Net", "only")));
        assert_eq!(narrowing("Fs", "read_only"), Some(("Fs", "read_only")));
        assert_eq!(narrowing("Fs", "stat"), None);
        assert_eq!(narrowing("Console", "only"), None);
    }

    #[test]
    fn prelude_lists_are_disjoint_except_own_variants() {
        // `Cancelled` is a type and its own variant; `Trap` is a record.
        for (c, _) in PRELUDE_CTORS {
            if prelude_type(c).is_some() {
                assert!(matches!(*c, "Cancelled" | "Trap"), "{c}");
            }
        }
        assert!(unique(prelude_types()));
    }
}
