KIND = "restructure behind unchanged tests"

STRUCTURE = {
    "rules": [
        ('exists', 'csv'),
        ('exists', 'json'),
        ('gone', 'export'),
        ('free of', 'csv', 'json'),
        ('free of', 'json', 'csv'),
    ],
    "goal": [
        ('-', 'export'),
        ('+', 'csv', 'table'),
        ('+', 'json', 'table'),
        ('+', 'app', 'csv'),
        ('+', 'app', 'json'),
    ],
    "faults": [
        ('export stays and passes calls on', [('+', 'export', 'csv'), ('+', 'export', 'json')]),
        ('there is no json module', [('-', 'json')]),
        ('there is no csv module', [('-', 'csv')]),
        ('json uses csv', [('+', 'json', 'csv')]),
        ('csv uses json', [('+', 'csv', 'json')]),
    ],
}
