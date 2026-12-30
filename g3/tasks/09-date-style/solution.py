KIND = "change a public signature"

EDITS = [
    ("from datetime import date, timedelta", "from datetime import date as plain_date, timedelta\n\nSTYLE = [\"iso\"]\n\nclass date(plain_date):\n    def __str__(self):\n        return f\"{self.day:02d}/{self.month:02d}/{self.year:04d}\" if STYLE[0] == \"dmy\" else self.isoformat()\n\n    __format__ = lambda self, spec: str(self)"),
    ('if a in ("--jobs", "--format"):', 'if a in ("--jobs", "--format", "--dates"):'),
    ('if o not in ("--jobs", "--format", "--verbose"):', 'if o not in ("--jobs", "--format", "--dates", "--verbose"):'),
    ('            fmt = v\n', '            fmt = v\n    for o, v in opts:\n        if o == "--dates":\n            if v not in ("iso", "dmy"):\n                raise Fail("--dates needs iso or dmy")\n            STYLE[0] = v\n'),
]

FAULTS = [
    ("month before day", '{self.day:02d}/{self.month:02d}/', '{self.month:02d}/{self.day:02d}/'),
    ("one digit for the 1st", '{self.day:02d}/', '{self.day}/'),
    ("history goes by the text", "items.sort(key=lambda x: x[:3])", "items.sort(key=lambda x: (str(x[0]), x[1], x[2]))"),
    ("the trial's last day stays iso", "trial to {e['on'] + timedelta(days=t - 1)}", "trial to {(e['on'] + timedelta(days=t - 1)).isoformat()}"),
    ("the letter's date stays iso", 'f"Date: {S}"', 'f"Date: {S.isoformat()}"'),
    ("the date in a paragraph stays iso", "{S + timedelta(days=14)}", "{(S + timedelta(days=14)).isoformat()}"),
    ("the steps of records stay iso", "{r['on']} {r['qty']}", "{r['on'].isoformat()} {r['qty']}"),
    ("the alert report stays iso", 'T(reached)', 'T(reached.isoformat())'),
    ("the payable day of an invoice stays iso", """f"payable  {inv['payable']}\"""", """f"payable  {inv['payable'].isoformat()}\""""),
]
