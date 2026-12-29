KIND = "restructure behind unchanged tests"

STRUCTURE = {
    "rules": [
        ('exists', 'rates'),
        ('exists', 'money'),
        ('free of', 'money', 'rates'),
        ('imports', 'catalog', 'rates'),
        ('imports', 'pricing', 'rates'),
    ],
    "goal": [
        ('+', 'rates', 'money'),
        ('+', 'catalog', 'rates'),
        ('+', 'pricing', 'rates'),
        ('+', 'fields', 'rates'),
    ],
    "faults": [
        ('there is no new module', [('-', 'rates')]),
        ('money hands rates on', [('+', 'money', 'rates')]),
        ('pricing still gets rates from money', [('-', 'pricing', 'rates')]),
        ('catalog still gets rates from money', [('-', 'catalog', 'rates')]),
        ('money is gone', [('-', 'money')]),
    ],
}
