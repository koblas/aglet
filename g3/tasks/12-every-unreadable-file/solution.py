KIND = "change a public signature"

EDITS = [
    ('        raise Fail(f"cannot read {rel}")', '        raise Unreadable(rel)'),
    ("def read_file(d, rel):", "class Unreadable(Exception):\n    pass\n\ndef read_file(d, rel):"),
    ('    cat_lines = read_file(d, "catalog.txt")\n    acc_lines = read_file(d, "accounts.txt")\n', """    unreadable = []

    def read(rel):
        try:
            return read_file(d, rel)
        except Unreadable:
            unreadable.append(rel)
            return []

    cat_lines = read("catalog.txt")
    acc_lines = read("accounts.txt")
"""),
    ('        raise Fail("cannot read usage")', '        unreadable.append("usage")'),
    ('ulines = [("usage/" + n, read_file(d, "usage/" + n)) for n in names]\n', 'ulines = [("usage/" + n, read("usage/" + n)) for n in names]\n    if unreadable:\n        raise Fail("cannot read " + ", ".join(unreadable))\n'),
]

FAULTS = [
    ("the catalog alone is named", '    acc_lines = read("accounts.txt")\n', '    if unreadable:\n        raise Fail("cannot read catalog.txt")\n    acc_lines = read("accounts.txt")\n'),
    ("usage files are not looked at once another is missing", '    if unreadable:\n        raise Fail("cannot read " + ', '    if "accounts.txt" in unreadable or "catalog.txt" in unreadable:\n        unreadable = [u for u in unreadable if not u.startswith("usage")]\n    if unreadable:\n        raise Fail("cannot read " + '),
    ("only the first usage file is named", 'raise Fail("cannot read " + ", ".join(unreadable))', 'raise Fail("cannot read " + ", ".join([u for u in unreadable if u[:6] != "usage/"] + [u for u in unreadable if u[:6] == "usage/"][:1]))'),
    ("the names stand in reverse", '", ".join(unreadable)', '", ".join(unreadable[::-1])'),
    ("a usage that is no directory ends the program at once", 'unreadable.append("usage")', 'raise Fail("cannot read usage")'),
    ("problems of the other files are printed instead", 'raise Fail("cannot read " + ", ".join(unreadable))', 'raise Fail("1 problem in the input")'),
    ("no space after the comma", '", ".join(unreadable)', '",".join(unreadable)'),
]
