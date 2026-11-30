//! Foreign idioms detected by the parser (spec section 14, note 002).
//!
//! phase B: `idiom_at(cursor) -> Option<code>` runs only on the error path,
//! when an E0050 is about to be reported, and scans at most 64 tokens. It
//! picks E0020, E0023–E0027, E0029–E0037, E0039 or E0041 from the table in
//! the design note. The success path has no special cases, so `case`,
//! `catch`, `from`, `try` and `switch` stay valid names.
