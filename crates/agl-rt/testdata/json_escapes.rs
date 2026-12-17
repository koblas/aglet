// Text and the JSON string it is written as. `agl-rt`'s `write_str` and
// `agl-llvm`'s `quoted` (member keys and tags, written at build time)
// must agree; both crates' tests `include!` this list.
&[
    ("", "\"\""),
    ("plain", "\"plain\""),
    ("q\"", "\"q\\\"\""),
    ("b\\", "\"b\\\\\""),
    ("\n\r\t", "\"\\n\\r\\t\""),
    ("\u{8}\u{c}", "\"\\u0008\\u000c\""),
    ("\u{0}\u{1}\u{1f}", "\"\\u0000\\u0001\\u001f\""),
    (" \u{7f}/", "\" \u{7f}/\""),
    ("é😀", "\"é😀\""),
]
