KIND = "restructure behind unchanged tests"

STRUCTURE = {
    "rules": [
        ('exists', 'standing'),
        ('exists', 'aging'),
        ('free of', 'standing', 'aging'),
        ('imports', 'aging', 'standing'),
        ('imports', 'reminder', 'standing'),
        ('free of', 'reminder', 'aging'),
    ],
    "goal": [
        ('+', 'standing', 'account'),
        ('+', 'standing', 'invoice'),
        ('+', 'aging', 'standing'),
        ('-', 'reminder', 'aging'),
        ('+', 'reminder', 'standing'),
    ],
    "faults": [
        ('there is no new module', [('-', 'standing')]),
        ('reminder still uses aging', [('+', 'reminder', 'aging')]),
        ('reminder reaches it through aging', [('-', 'reminder', 'standing'), ('+', 'reminder', 'aging')]),
        ('standing uses aging', [('+', 'standing', 'aging')]),
        ('aging keeps a copy of its own', [('-', 'aging', 'standing')]),
        ('aging is gone', [('-', 'aging')]),
    ],
}
