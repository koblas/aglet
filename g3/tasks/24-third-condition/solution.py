KIND = "fix a bug"

FAULTS = [
    ('the planted bug: only one more condition is read after an and', '        while iskw(peek(), "and"):\n', '        if iskw(peek(), "and"):\n'),
    ('only two conditions are kept', '        while iskw(peek(), "and"):\n            take()\n            node = ("and", node, single())', '        while iskw(peek(), "and"):\n            take()\n            node = ("and", node, single())\n            while iskw(peek(), "and"):\n                take()\n                single()'),
    ('or is read like and', '        while iskw(peek(), "and"):\n', '        while iskw(peek(), "and", "or"):\n'),
    ('up to three conditions are read', '        while iskw(peek(), "and"):\n', '        for _ in range(2):\n            if not iskw(peek(), "and"):\n                break\n'),
    ('only two sides of an or are read', '        while iskw(peek(), "or"):\n', '        if iskw(peek(), "or"):\n'),
]
