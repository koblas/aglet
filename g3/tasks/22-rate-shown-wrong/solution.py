KIND = "fix a bug"

FAULTS = [
    ('the planted bug: zeros are taken off the whole part', 'return f"{whole}.{f}" if f else f"{whole}"', 'return f"{whole}.{f}" if f else f"{whole}".rstrip("0") or "0"'),
    ('no zeros are taken off the decimals', 'return f"{whole}.{f}" if f else f"{whole}"', 'return f"{whole}.{frac:06d}" if f else f"{whole}"'),
    ('a whole rate shows a decimal', 'return f"{whole}.{f}" if f else f"{whole}"', 'return f"{whole}.{f}" if f else f"{whole}.0"'),
    ('zeros at the start of the decimals are lost', 'return f"{whole}.{f}" if f else f"{whole}"', 'return f"{whole}.{int(f)}" if f else f"{whole}"'),
    ('only one zero is spared', 'return f"{whole}.{f}" if f else f"{whole}"', 'return f"{whole}.{f}" if f else f"{whole}".replace("00", "0")'),
]
