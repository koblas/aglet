KIND = "restructure behind unchanged tests"

STRUCTURE = {
    "rules": [
        ('exists', 'references'),
        ('exists', 'sequence'),
        ('imports', 'load', 'references'),
        ('imports', 'load', 'sequence'),
        ('free of', 'references', 'load'),
        ('free of', 'references', 'source'),
        ('free of', 'sequence', 'load'),
        ('free of', 'sequence', 'source'),
        ('free of', 'references', 'sequence'),
        ('free of', 'sequence', 'references'),
    ],
    "goal": [
        ('+', 'references', 'problem'),
        ('+', 'sequence', 'problem'),
        ('+', 'load', 'references'),
        ('+', 'load', 'sequence'),
    ],
    "faults": [
        ('stage 3 has no module', [('-', 'sequence')]),
        ('stage 2 has no module', [('-', 'references')]),
        ('a module is never used', [('-', 'load', 'references')]),
        ('stage 3 runs stage 2', [('+', 'sequence', 'references')]),
        ('a stage reads files', [('+', 'references', 'source')]),
        ('stages call back into load', [('+', 'sequence', 'load')]),
    ],
}
