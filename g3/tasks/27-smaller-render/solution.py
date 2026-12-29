KIND = "restructure behind unchanged tests"

STRUCTURE = {
    "rules": [
        ('exists', 'explain'),
        ('exists', 'summary'),
        ('exists', 'render'),
        ('free of', 'render', 'journal'),
        ('free of', 'render', 'load'),
        ('free of', 'render', 'pricing'),
        ('free of', 'render', 'reminder'),
        ('free of', 'render', 'wrap'),
        ('free of', 'explain', 'render'),
        ('free of', 'summary', 'render'),
    ],
    "goal": [
        ('+', 'explain', 'invoice'),
        ('+', 'summary', 'money'),
        ('-', 'render', 'journal'),
        ('-', 'render', 'load'),
        ('-', 'render', 'pricing'),
        ('-', 'render', 'reminder'),
        ('-', 'render', 'wrap'),
    ],
    "faults": [
        ('there is no summary module', [('-', 'summary')]),
        ('there is no explain module', [('-', 'explain')]),
        ('render still prints the journal', [('+', 'render', 'journal')]),
        ('render still prints the counts', [('+', 'render', 'load')]),
        ('render still wraps letters', [('+', 'render', 'wrap')]),
        ('explain goes through render', [('+', 'explain', 'render')]),
        ('render still prints the steps', [('+', 'render', 'pricing')]),
    ],
}
