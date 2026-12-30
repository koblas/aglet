#!/usr/bin/env python3
"""A model of g3/reference/SPEC.md. It gives the expected files of the tasks.

The second reader of the spec wrote it from the spec alone. A task's solution.py edits this text,
so keep it plain. Never give it to a model that works on a task.
"""
import os
import re
import sys
from datetime import date, timedelta

# ---------- money / calendar ----------

def rnd(n, d):
    return (2 * n + d) // (2 * d)

def money(c):
    s = "-" if c < 0 else ""
    c = abs(c)
    return f"{s}{c // 100}.{c % 100:02d}"

def neg(c):
    return "-" + money(c)

def pct(h):
    return f"{h // 100}.{h % 100:02d}%"

def rate_text(r):
    whole, frac = divmod(r, 1000000)
    f = f"{frac:06d}".rstrip("0")
    return f"{whole}.{f}" if f else f"{whole}"

def parse_date(s):
    if not re.fullmatch(r"\d{4}-\d{2}-\d{2}", s):
        return None
    y, m, d = int(s[:4]), int(s[5:7]), int(s[8:])
    if not 2000 <= y <= 2099:
        return None
    try:
        return date(y, m, d)
    except ValueError:
        return None

def parse_period(s):
    if not re.fullmatch(r"\d{4}-\d{2}", s):
        return None
    y, m = int(s[:4]), int(s[5:])
    if not 2000 <= y <= 2099 or not 1 <= m <= 12:
        return None
    return (y, m)

def pnext(p):
    y, m = p
    return (y + 1, 1) if m == 12 else (y, m + 1)

def pprev(p):
    y, m = p
    return (y - 1, 12) if m == 1 else (y, m - 1)

def pfirst(p):
    return date(p[0], p[1], 1)

def ptext(p):
    return f"{p[0]:04d}-{p[1]:02d}"

def pof(d):
    return (d.year, d.month)

def padd(p, n):
    k = p[0] * 12 + p[1] - 1 + n
    return (k // 12, k % 12 + 1)

# ---------- record ----------

class Fail(Exception):
    pass

def parse_quoted(s, i):
    """s[i] == '"'. Returns (value, index after closing quote) or None."""
    i += 1
    out = []
    while i < len(s):
        ch = s[i]
        if ch == '"':
            return "".join(out), i + 1
        if ch == "\\":
            if i + 1 < len(s) and s[i + 1] in '"\\':
                out.append(s[i + 1])
                i += 2
                continue
            return None
        out.append(ch)
        i += 1
    return None

def parse_line(line):
    """None for a skipped line, ('bad', msg) or ('rec', kind, [(name, value)])."""
    st = line.lstrip(" ")
    if st == "" or st[0] == "#":
        return None
    i = len(line) - len(st)
    j = i
    while j < len(line) and "a" <= line[j] <= "z":
        j += 1
    if j == i or (j < len(line) and line[j] != " "):
        return ("bad", "expected a record kind")
    kind = line[i:j]
    fields = []
    i = j
    while True:
        while i < len(line) and line[i] == " ":
            i += 1
        if i >= len(line):
            break
        col = i + 1
        bad = ("bad", f"malformed field at column {col}")
        j = i
        while j < len(line) and (("a" <= line[j] <= "z") or line[j] == "_"):
            j += 1
        if j == i or j >= len(line) or line[j] != "=":
            return bad
        name = line[i:j]
        i = j + 1
        if i < len(line) and line[i] == '"':
            got = parse_quoted(line, i)
            if got is None:
                return bad
            value, i = got
        else:
            j = i
            while j < len(line) and line[j] not in ' "':
                j += 1
            if j == i:
                return bad
            value = line[i:j]
            i = j
        if i < len(line) and line[i] != " ":
            return bad
        fields.append((name, value))
    seen = set()
    for name, _ in fields:
        if name in seen:
            return ("bad", f"field {name} given twice")
        seen.add(name)
    return ("rec", kind, fields)

# ---------- fields ----------

def t_id(v):
    return v if re.fullmatch(r"[a-z0-9][a-z0-9-]{0,23}", v) else None

def t_text(v):
    return v if 1 <= len(v) <= 60 else None

def t_region(v):
    return v if re.fullmatch(r"[A-Z]{2}", v) else None

def t_count(lo=0, hi=None):
    def f(v):
        if not re.fullmatch(r"\d{1,9}", v):
            return None
        n = int(v)
        if n < lo or (hi is not None and n > hi):
            return None
        return n
    return f

def t_money(v):
    if not re.fullmatch(r"\d{1,7}\.\d{2}", v):
        return None
    return int(v.replace(".", ""))

def t_rate(v):
    if not re.fullmatch(r"\d{1,3}(\.\d{1,6})?", v):
        return None
    w, _, f = v.partition(".")
    return int(w) * 1000000 + int((f + "000000")[:6])

def t_percent(v):
    if not re.fullmatch(r"\d{1,3}(\.\d{1,2})?", v):
        return None
    w, _, f = v.partition(".")
    n = int(w) * 100 + int((f + "00")[:2])
    return n if n <= 10000 else None

def t_flag(v):
    return {"yes": True, "no": False}.get(v)

def t_enum(*names):
    return lambda v: v if v in names else None

def t_tiers(v):
    parts = v.split(",")
    out = []
    prev = 0
    for k, part in enumerate(parts):
        if ":" not in part:
            return None
        b, r = part.split(":", 1)
        rr = t_rate(r)
        if rr is None:
            return None
        last = k == len(parts) - 1
        if last:
            if b != "*":
                return None
            out.append((None, rr))
        else:
            n = t_count(1)(b)
            if n is None or n <= prev:
                return None
            prev = n
            out.append((n, rr))
    return out

REQ, OPT = True, False
count0 = t_count()
MODELS = {
    "flat": [("rate", t_rate, REQ), ("included", count0, OPT)],
    "graduated": [("tiers", t_tiers, REQ), ("included", count0, OPT)],
    "volume": [("tiers", t_tiers, REQ), ("included", count0, OPT)],
    "package": [("size", t_count(1), REQ), ("price", t_money, REQ), ("included", count0, OPT)],
}
CATALOG = {
    "meter": [("id", t_id, REQ), ("name", t_text, REQ), ("unit", t_id, REQ), ("agg", t_enum("sum", "max", "last"), OPT)],
    "plan": [("id", t_id, REQ), ("name", t_text, REQ), ("fee", t_money, REQ), ("trial", t_count(0, 365), OPT), ("minimum", t_money, OPT)],
    "charge": [("plan", t_id, REQ), ("meter", t_id, REQ), ("model", t_enum(*MODELS), REQ)],
    "coupon": [("id", t_id, REQ), ("kind", t_enum("percent", "amount"), REQ), ("value", None, REQ),
               ("scope", t_enum("all", "fees", "usage"), OPT), ("months", t_count(1, 120), OPT)],
    "tax": [("region", t_region, REQ), ("name", t_text, REQ), ("rate", t_percent, REQ)],
}
EV = [("account", t_id, REQ), ("on", parse_date, REQ)]
seats = t_count(1, 9999)
ACCOUNTS = {
    "account": [("id", t_id, REQ), ("name", t_text, REQ), ("region", t_region, REQ), ("exempt", t_flag, OPT), ("terms", t_count(0, 365), OPT)],
    "alert": [("id", t_id, REQ), ("account", t_id, REQ), ("meter", t_id, REQ), ("above", count0, REQ)],
    "subscribe": EV + [("plan", t_id, REQ), ("seats", seats, OPT)],
    "change": EV + [("plan", t_id, OPT), ("seats", seats, OPT)],
    "cancel": EV,
    "redeem": EV + [("coupon", t_id, REQ)],
    "credit": EV + [("amount", t_money, REQ), ("note", t_text, OPT)],
    "extra": EV + [("amount", t_money, REQ), ("text", t_text, REQ)],
    "payment": EV + [("amount", t_money, REQ)],
}
USAGE = {"use": [("id", t_id, REQ), ("account", t_id, REQ), ("meter", t_id, REQ), ("on", parse_date, REQ), ("qty", count0, REQ)]}
EVENTS = ("subscribe", "change", "cancel", "redeem", "credit", "extra", "payment")

def check_record(schema, kind, fields):
    """Returns ('bad', msg) or ('ok', dict)."""
    if kind not in schema:
        return ("bad", f"unknown record kind: {kind}")
    given = dict(fields)
    table = list(schema[kind])
    if kind == "charge":
        if "model" not in given:
            return ("bad", "missing field: model")
        if given["model"] not in MODELS:
            return ("bad", f'bad model: "{given["model"]}"')
        table += MODELS[given["model"]]
    names = [t[0] for t in table]
    for name, _ in fields:
        if name not in names:
            return ("bad", f"unknown field: {name}")
    for name, _, req in table:
        if req and name not in given:
            return ("bad", f"missing field: {name}")
        if kind == "change" and name == "plan" and "plan" not in given and "seats" not in given:
            return ("bad", "missing field: plan")
    out = {}
    for name, typ, _ in table:
        if name not in given:
            continue
        if kind == "coupon" and name == "value":
            typ = t_percent if out.get("kind") == "percent" else t_money
        v = typ(given[name])
        if v is None:
            return ("bad", f'bad {name}: "{given[name]}"')
        out[name] = v
    return ("ok", out)

# ---------- load ----------

def read_file(d, rel):
    try:
        with open(os.path.join(d, rel), "rb") as f:
            data = f.read().decode("latin-1")
    except OSError:
        raise Fail(f"cannot read {rel}")
    lines = data.split("\n")
    if lines and lines[-1] == "":
        lines.pop()
    return lines

def stage1(schema, rel, lines, problems):
    recs = []
    for n, line in enumerate(lines, 1):
        p = parse_line(line)
        if p is None:
            continue
        if p[0] == "rec":
            p = check_record(schema, p[1], p[2])
            if p[0] == "ok":
                r = p[1]
                r["_kind"] = None
                recs.append((n, r))
                continue
            kindp = p
        if p[0] == "bad":
            problems.append((rel, n, p[1]))
    return recs

class Data:
    pass

def load(d):
    problems = []
    cat_lines = read_file(d, "catalog.txt")
    acc_lines = read_file(d, "accounts.txt")
    udir = os.path.join(d, "usage")
    names = []
    if os.path.exists(udir) and not os.path.isdir(udir):
        raise Fail("cannot read usage")
    if os.path.isdir(udir):
        names = sorted((n for n in os.listdir(udir) if n.endswith(".txt")),
                       key=lambda s: s.encode())
    ulines = [("usage/" + n, read_file(d, "usage/" + n)) for n in names]

    def recs_of(schema, rel, lines):
        out = []
        for n, line in enumerate(lines, 1):
            p = parse_line(line)
            if p is None:
                continue
            if p[0] == "rec":
                kind = p[1]
                p = check_record(schema, kind, p[2])
                if p[0] == "ok":
                    out.append((rel, n, kind, p[1]))
                    continue
            problems.append((rel, n, p[1]))
        return out

    cat = recs_of(CATALOG, "catalog.txt", cat_lines)
    acc = recs_of(ACCOUNTS, "accounts.txt", acc_lines)
    use = []
    for rel, lines in ulines:
        use += recs_of(USAGE, rel, lines)

    D = Data()
    D.counts = {}
    D.files = len(ulines)
    D.records = len(use)
    if problems:
        return D, problems

    # stage 2
    defined = {"meter": set(), "plan": set(), "coupon": set(), "account": set()}
    for _, _, kind, r in cat + acc:
        if kind in defined:
            defined[kind].add(r["id"])
    seen = {}
    first_use = {}
    D.repeats = 0
    D.usage = []
    order = {"catalog.txt": 0, "accounts.txt": 1}

    def key_of(kind, r):
        if kind == "charge":
            return f'{r["plan"]}/{r["meter"]}'
        if kind == "tax":
            return r["region"]
        return r["id"]

    for rel, n, kind, r in cat + acc + use:
        if kind in ("meter", "plan", "charge", "coupon", "tax", "account", "alert"):
            k = (kind, key_of(kind, r))
            if k in seen:
                problems.append((rel, n, f"duplicate {kind}: {k[1]}"))
                continue
            seen[k] = True
        if kind == "use":
            vals = (r["account"], r["meter"], r["on"], r["qty"])
            if r["id"] in first_use:
                if first_use[r["id"]] != vals:
                    problems.append((rel, n, f'usage {r["id"]} reused with other values'))
                else:
                    D.repeats += 1
            else:
                first_use[r["id"]] = vals
            if (rel, n) in {(p[0], p[1]) for p in problems}:
                continue
        schema = CATALOG if rel == "catalog.txt" else ACCOUNTS if rel == "accounts.txt" else USAGE
        table = [t[0] for t in schema[kind]]
        hit = False
        for name in table:
            if name in defined and name in r and not (kind in defined and name == "id"):
                if r[name] not in defined[name]:
                    problems.append((rel, n, f"no such {name}: {r[name]}"))
                    hit = True
                    break
        if kind == "use" and not hit:
            pass
    if problems:
        return D, problems

    D.meters = {}
    D.plans = {}
    D.charges = []
    D.coupons = {}
    D.taxes = {}
    for _, n, kind, r in cat:
        if kind == "meter":
            r.setdefault("agg", "sum")
            D.meters[r["id"]] = r
        elif kind == "plan":
            r.setdefault("trial", 0)
            r.setdefault("minimum", 0)
            D.plans[r["id"]] = r
        elif kind == "charge":
            r.setdefault("included", 0)
            D.charges.append(r)
        elif kind == "coupon":
            r.setdefault("scope", "all")
            r.setdefault("months", None)
            D.coupons[r["id"]] = r
        elif kind == "tax":
            D.taxes[r["region"]] = r
    D.accounts = {}
    D.alerts = []
    D.events = {}
    nevents = 0
    for _, n, kind, r in acc:
        if kind == "account":
            r.setdefault("exempt", False)
            r.setdefault("terms", 30)
            D.accounts[r["id"]] = r
        elif kind == "alert":
            D.alerts.append(r)
        else:
            nevents += 1
            r["kind"] = kind
            r["line"] = n
            D.events.setdefault(r["account"], []).append(r)
    D.usage = {}
    D.allusage = []
    seen_ids = set()
    idx = 0
    for rel, n, kind, r in use:
        if r["id"] in seen_ids:
            continue
        seen_ids.add(r["id"])
        r["idx"] = idx
        idx += 1
        D.usage.setdefault(r["account"], []).append(r)
        D.allusage.append(r)

    # stage 3
    for a in D.accounts:
        evs = sorted(D.events.get(a, []), key=lambda e: (e["on"], e["line"]))
        running = False
        redeemed = set()
        good = []
        for e in evs:
            k = e["kind"]
            if k == "subscribe":
                if running:
                    problems.append(("accounts.txt", e["line"], "already subscribed"))
                    continue
                running = True
            elif k in ("change", "cancel"):
                if not running:
                    problems.append(("accounts.txt", e["line"], "not subscribed"))
                    continue
                if k == "cancel":
                    running = False
            elif k == "redeem":
                if e["coupon"] in redeemed:
                    problems.append(("accounts.txt", e["line"], f'coupon already redeemed: {e["coupon"]}'))
                    continue
                redeemed.add(e["coupon"])
            good.append(e)
        D.events[a] = good
    if problems:
        problems.sort(key=lambda p: p[1])
        return D, problems

    D.counts = [("meters", len(D.meters)), ("plans", len(D.plans)), ("charges", len(D.charges)),
                ("coupons", len(D.coupons)), ("taxes", len(D.taxes)), ("accounts", len(D.accounts)),
                ("alerts", len(D.alerts)), ("events", nevents), ("files", D.files),
                ("records", D.records), ("repeats", D.repeats)]
    return D, []

# ---------- timeline ----------

def segments(D, a):
    segs = []
    cur = None
    for e in D.events.get(a, []):
        k = e["kind"]
        if k == "subscribe":
            t = D.plans[e["plan"]]["trial"]
            cur = dict(start=e["on"], plan=e["plan"], seats=e.get("seats", 1), ts=e["on"], te=e["on"] + timedelta(days=t))
        elif k == "change":
            if e["on"] > cur["start"]:
                segs.append(dict(cur, end=e["on"]))
            cur = dict(cur, start=e["on"], plan=e.get("plan", cur["plan"]), seats=e.get("seats", cur["seats"]))
        elif k == "cancel":
            if e["on"] > cur["start"]:
                segs.append(dict(cur, end=e["on"]))
            cur = None
    if cur:
        segs.append(dict(cur, end=None))
    return segs

def overlap(a0, a1, b0, b1):
    lo, hi = max(a0, b0), min(a1, b1)
    return max(0, (hi - lo).days)

# ---------- pricing ----------

def price(ch, q):
    m = ch["model"]
    if m == "flat":
        amt = rnd(q * ch["rate"], 10000)
        return amt, [f"flat {q} x {rate_text(ch['rate'])} = {money(amt)}"]
    if m == "graduated":
        steps, total, prev = [], 0, 0
        for i, (b, r) in enumerate(ch["tiers"], 1):
            top = q if b is None else min(q, b)
            units = max(0, top - prev)
            if units > 0:
                steps.append(f"tier {i}: {units} x {rate_text(r)}")
                total += units * r
            if b is not None:
                prev = b
        amt = rnd(total, 10000)
        return amt, steps + [f"graduated = {money(amt)}"]
    if m == "volume":
        for b, r in ch["tiers"]:
            if b is None or b >= q:
                amt = rnd(q * r, 10000)
                return amt, [f"volume {q} x {rate_text(r)} = {money(amt)}"]
    if m == "package":
        n = -(-q // ch["size"])
        amt = n * ch["price"]
        return amt, [f"package {n} x {money(ch['price'])} = {money(amt)}"]

# ---------- invoices ----------

def month_lines(D, a, segs, p):
    first, nxt = pfirst(p), pfirst(pnext(p))
    Dd = (nxt - first).days
    lines = []
    for s in segs:
        start = max(s["start"], first)
        end = nxt if s["end"] is None else min(s["end"], nxt)
        d = (end - start).days
        if d <= 0:
            continue
        c = d - overlap(start, end, s["ts"], s["te"])
        plan = D.plans[s["plan"]]
        if c > 0:
            amt = rnd(plan["fee"] * s["seats"] * c, Dd)
            st = "1 seat" if s["seats"] == 1 else f"{s['seats']} seats"
            lines.append(dict(kind="fee", plan=s["plan"], amount=amt, text=f"{plan['name']}, {st}, {c} of {Dd} days",
                              steps=[f"fee {money(plan['fee'])} x {s['seats']} x {c} / {Dd} = {money(amt)}"]))
        usum = 0
        for ch in D.charges:
            if ch["plan"] != s["plan"]:
                continue
            recs = [r for r in D.usage.get(a, []) if r["meter"] == ch["meter"] and start <= r["on"] < end
                    and not (s["ts"] <= r["on"] < s["te"])]
            if not recs:
                continue
            recs.sort(key=lambda r: (r["on"], r["idx"]))
            meter = D.meters[ch["meter"]]
            agg = meter["agg"]
            if agg == "sum":
                q = sum(r["qty"] for r in recs)
            elif agg == "max":
                q = max(r["qty"] for r in recs)
            else:
                q = recs[-1]["qty"]
            allow = ch["included"] * d // Dd
            bill = max(0, q - allow)
            amt, psteps = price(ch, bill)
            steps = [f"{r['id']} {r['on']} {r['qty']}" for r in recs]
            steps.append(f"{agg} = {q}")
            if ch["included"] != 0:
                steps.append(f"included {ch['included']} x {d} / {Dd} = {allow}")
            steps.append(f"billable {bill}")
            steps += psteps
            usum += amt
            lines.append(dict(kind="usage", plan=s["plan"], meter=ch["meter"], amount=amt, qty=q, billable=bill,
                              text=f"{meter['name']}: {q} {meter['unit']}, {allow} included", steps=steps))
        m = rnd(plan["minimum"] * c, Dd)
        if usum < m:
            lines.append(dict(kind="minimum", plan=s["plan"], amount=m - usum, text=f"{plan['name']}: minimum usage",
                              steps=[f"minimum {money(plan['minimum'])} x {c} / {Dd} = {money(m)}", f"usage {money(usum)}",
                                     f"short {money(m - usum)}"]))
    for e in D.events.get(a, []):
        if e["kind"] == "extra" and pof(e["on"]) == p:
            lines.append(dict(kind="extra", plan=None, amount=e["amount"], text=e["text"],
                              steps=[f"extra {e['on']} = {money(e['amount'])}"]))
    return lines

def account_invoices(D, a, upto):
    evs = D.events.get(a, [])
    out = {}
    if not evs:
        return out
    acc = D.accounts[a]
    segs = segments(D, a)
    p = pof(evs[0]["on"])
    used = 0
    while p <= upto:
        lines = month_lines(D, a, segs, p)
        if lines:
            last = pfirst(pnext(p)) - timedelta(days=1)
            sub = sum(l["amount"] for l in lines)
            left = sub
            discs = []
            for e in evs:
                if e["kind"] != "redeem":
                    continue
                cp = D.coupons[e["coupon"]]
                rp = pof(e["on"])
                if p < rp or (cp["months"] is not None and p >= padd(rp, cp["months"])):
                    continue
                kinds = {"all": ("fee", "usage", "minimum", "extra"), "fees": ("fee",), "usage": ("usage", "minimum")}[cp["scope"]]
                base = min(sum(l["amount"] for l in lines if l["kind"] in kinds), left)
                amt = rnd(base * cp["value"], 10000) if cp["kind"] == "percent" else min(cp["value"], base)
                if amt > 0:
                    discs.append((cp["id"], amt))
                    left -= amt
            taxable = left
            tax = None
            tx = D.taxes.get(acc["region"])
            if tx and not acc["exempt"]:
                tax = rnd(taxable * tx["rate"], 10000)
            total = taxable + (tax or 0)
            bal = sum(e["amount"] for e in evs if e["kind"] == "credit" and e["on"] <= last) - used
            credit = min(bal, total)
            used += credit
            issued = pfirst(pnext(p))
            out[p] = dict(account=a, period=p, lines=lines, subtotal=sub, discounts=discs, taxable=taxable, tax=tax,
                          taxrow=tx, total=total, credit=credit, due=total - credit, issued=issued,
                          payable=issued + timedelta(days=acc["terms"]))
        p = pnext(p)
    return out

def all_invoices(D, upto):
    by = {a: account_invoices(D, a, upto) for a in sorted(D.accounts, key=lambda s: s.encode())}
    periods = {}
    for a, invs in by.items():
        for p, inv in invs.items():
            periods.setdefault(p, []).append(inv)
    for p, invs in periods.items():
        for i, inv in enumerate(invs, 1):
            inv["number"] = f"{ptext(p)}/{i:04d}"
    return by, periods

def unrated(D, r):
    for s in segments(D, r["account"]):
        if s["start"] <= r["on"] and (s["end"] is None or r["on"] < s["end"]):
            return not any(ch["plan"] == s["plan"] and ch["meter"] == r["meter"] for ch in D.charges)
    return True

# ---------- aging ----------

def standing(D, a, invs, p):
    S = pfirst(pnext(p))
    paid = sum(e["amount"] for e in D.events.get(a, []) if e["kind"] == "payment" and e["on"] <= S)
    rows = []
    for q in sorted(invs):
        if q > p:
            continue
        inv = invs[q]
        pay = min(paid, inv["due"])
        paid -= pay
        rows.append((inv, inv["due"] - pay, (S - inv["payable"]).days))
    late = max([dl for _, o, dl in rows if o > 0], default=0)
    stage = "ok" if late <= 0 else "reminder" if late <= 14 else "warning" if late <= 45 else "suspend"
    return S, rows, paid, stage, late

def bucket(dl):
    return 0 if dl <= 0 else 1 if dl <= 30 else 2 if dl <= 60 else 3 if dl <= 90 else 4

# ---------- table ----------
# A cell is ('t', text), ('n', text) for a number, or None for empty.

def T(s):
    return ("t", str(s))

def N(s):
    return ("n", str(s))

def table_text(header, rows, right, show_header=True):
    allrows = ([[T(h) for h in header]] if show_header else []) + rows
    txt = [[("-" if c is None else c[1]) for c in row] for row in allrows]
    w = [max(len(r[i]) for r in txt) for i in range(len(header))]
    out = []
    for r in txt:
        cells = [(r[i].rjust(w[i]) if right[i] else r[i].ljust(w[i])) for i in range(len(r))]
        out.append("  ".join(cells).rstrip(" "))
    return out

def table_csv(header, rows):
    def cell(c):
        if c is None:
            return ""
        s = c[1]
        if "," in s or '"' in s:
            return '"' + s.replace('"', '""') + '"'
        return s
    return [",".join(header)] + [",".join(cell(c) for c in r) for r in rows]

def table_json(header, rows):
    if not rows:
        return ["[]"]
    def cell(c):
        if c is None:
            return "null"
        if c[0] == "n":
            return c[1]
        return '"' + c[1].replace("\\", "\\\\").replace('"', '\\"') + '"'
    out = ["["]
    for i, r in enumerate(rows):
        obj = ", ".join(f'"{h}": {cell(c)}' for h, c in zip(header, r))
        out.append("  {" + obj + "}" + ("," if i < len(rows) - 1 else ""))
    out.append("]")
    return out

def emit_table(fmt, header, rows, right, total=None, above=()):
    if fmt == "csv":
        return table_csv(header, rows)
    if fmt == "json":
        return table_json(header, rows)
    return list(above) + table_text(header, rows + ([total] if total else []), right)

# ---------- render ----------

def render_invoice(D, inv):
    acc = D.accounts[inv["account"]]
    p = inv["period"]
    out = [f"INVOICE {inv['number']}", f"account  {acc['id']} ({acc['name']})",
           f"period   {pfirst(p)} to {pfirst(pnext(p)) - timedelta(days=1)}",
           f"issued   {inv['issued']}", f"payable  {inv['payable']}", ""]
    out += table_text(["line", "amount"], [[T(l["text"]), N(money(l["amount"]))] for l in inv["lines"]], [False, True])
    out.append("")
    rows = [[T("subtotal"), N(money(inv["subtotal"]))]]
    for cid, amt in inv["discounts"]:
        rows.append([T(f"coupon {cid}"), N(neg(amt))])
    if inv["tax"] is not None:
        rows.append([T(f"tax {inv['taxrow']['name']} {pct(inv['taxrow']['rate'])}"), N(money(inv["tax"]))])
    rows.append([T("total"), N(money(inv["total"]))])
    if inv["credit"] > 0:
        rows.append([T("credit"), N(neg(inv["credit"]))])
    rows.append([T("due"), N(money(inv["due"]))])
    out += table_text(["", ""], rows, [False, True], show_header=False)
    return out

def render_explain(inv):
    out = [f"EXPLAIN {inv['number']}"]
    for i, l in enumerate(inv["lines"], 1):
        out.append(f"{i}. {l['text']}".rstrip(" "))
        out += ["   " + s for s in l["steps"]]
    return out

def journal(D, inv):
    region = D.accounts[inv["account"]]["region"]
    def s(k):
        return sum(l["amount"] for l in inv["lines"] if l["kind"] in k)
    posts = [("debit", "receivable", inv["due"]), ("debit", "account-credit", inv["credit"]),
             ("debit", "discounts", sum(a for _, a in inv["discounts"])),
             ("credit", "revenue-fees", s(("fee",))), ("credit", "revenue-usage", s(("usage", "minimum"))),
             ("credit", "revenue-extra", s(("extra",))), ("credit", f"tax-{region}", inv["tax"] or 0)]
    assert sum(a for side, _, a in posts if side == "debit") == sum(a for side, _, a in posts if side == "credit")
    return [f"{inv['number']} {inv['account']}"] + [f"  {side} {book} {money(a)}" for side, book, a in posts if a != 0]

def wrap(text, width=60):
    out, cur = [], ""
    for w in text.split():
        if cur and len(cur) + 1 + len(w) <= width:
            cur += " " + w
        else:
            if cur:
                out.append(cur)
            cur = w
    if cur:
        out.append(cur)
    return out

# ---------- filter ----------

class FilterError(Exception):
    def __init__(self, n, what):
        self.msg = f"bad filter at {n}: {what}"

WORD = set("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789.-_")
TEXTF = ("account", "name", "region", "plan")
AMTF = ("subtotal", "discount", "tax", "total", "credit", "due")
FIELDS = TEXTF + ("exempt", "lines") + AMTF

def tokens(s):
    out = []
    i = 0
    while i < len(s):
        ch = s[i]
        if ch == " ":
            i += 1
        elif ch in WORD:
            j = i
            while j < len(s) and s[j] in WORD:
                j += 1
            out.append(("word", s[i:j], i + 1))
            i = j
        elif ch == '"':
            got = parse_quoted(s, i)
            if got is None:
                raise FilterError(i + 1, "malformed quote")
            out.append(("quote", got[0], i + 1))
            i = got[1]
        elif s[i:i + 2] in ("!=", "<=", ">="):
            out.append(("op", s[i:i + 2], i + 1))
            i += 2
        elif ch in "=<>~":
            out.append(("op", ch, i + 1))
            i += 1
        elif ch in "()":
            out.append((ch, ch, i + 1))
            i += 1
        else:
            raise FilterError(i + 1, "unexpected character")
    out.append(("end", "", len(s) + 1))
    return out

def parse_filter(s):
    toks = tokens(s)
    pos = [0]
    def peek():
        return toks[pos[0]]
    def take():
        pos[0] += 1
        return toks[pos[0] - 1]
    def iskw(t, *kw):
        return t[0] == "word" and t[1] in kw
    def filt():
        node = both()
        while iskw(peek(), "or"):
            take()
            node = ("or", node, both())
        return node
    def both():
        node = single()
        while iskw(peek(), "and"):
            take()
            node = ("and", node, single())
        return node
    def single():
        t = take()
        if iskw(t, "not"):
            return ("not", single())
        if t[0] == "(":
            node = filt()
            t = take()
            if t[0] != ")":
                raise FilterError(t[2], "expected )")
            return node
        if t[0] != "word" or iskw(t, "and", "or"):
            raise FilterError(t[2], "expected a field")
        field = t[1]
        if field not in FIELDS:
            raise FilterError(t[2], f"unknown field {field}")
        o = take()
        if o[0] != "op":
            raise FilterError(o[2], "expected an operator")
        if field in TEXTF:
            ok = o[1] in ("=", "!=", "~")
        elif field == "exempt":
            ok = o[1] in ("=", "!=")
        else:
            ok = o[1] != "~"
        if not ok:
            raise FilterError(o[2], f"{o[1]} does not go with {field}")
        v = take()
        if not (v[0] == "quote" or (v[0] == "word" and not iskw(v, "and", "or", "not"))):
            raise FilterError(v[2], "expected a value")
        val = v[1]
        if field == "exempt":
            val = t_flag(val)
        elif field == "lines":
            val = count0(val)
        elif field in AMTF:
            m = t_money(val)
            if m is None:
                c = count0(val)
                m = None if c is None else c * 100
            val = m
        if val is None:
            raise FilterError(v[2], f'bad value "{v[1]}"')
        return ("cmp", field, o[1], val)
    node = filt()
    t = peek()
    if t[0] != "end":
        raise FilterError(t[2], "expected and, or or the end")
    return node

def match(D, node, inv):
    k = node[0]
    if k == "or":
        return match(D, node[1], inv) or match(D, node[2], inv)
    if k == "and":
        return match(D, node[1], inv) and match(D, node[2], inv)
    if k == "not":
        return not match(D, node[1], inv)
    _, f, op, v = node
    acc = D.accounts[inv["account"]]
    if f == "plan":
        plans = {l["plan"] for l in inv["lines"] if l["plan"]}
        if op == "~":
            return any(v in x for x in plans)
        return (v in plans) == (op == "=")
    if f in ("account", "name", "region"):
        a = acc["id"] if f == "account" else acc[f]
        return v in a if op == "~" else (a == v) == (op == "=")
    if f == "exempt":
        a = acc["exempt"]
    elif f == "lines":
        a = len(inv["lines"])
    elif f == "discount":
        a = sum(x for _, x in inv["discounts"])
    elif f == "tax":
        a = inv["tax"] or 0
    else:
        a = inv[f]
    return {"=": a == v, "!=": a != v, "<": a < v, "<=": a <= v, ">": a > v, ">=": a >= v}[op]

# ---------- options / app ----------

COMMANDS = {"check": 1, "bill": 2, "invoice": 3, "explain": 3, "compare": 3, "find": 3, "report": 3, "history": 3, "remind": 2}
REPORTS = ("revenue", "usage", "tax", "aging", "alerts")

def parse_args(argv):
    args, opts = [], []
    i = 0
    while i < len(argv):
        a = argv[i]
        if a.startswith("--"):
            if a in ("--jobs", "--format"):
                opts.append((a, argv[i + 1] if i + 1 < len(argv) else None))
                i += 2
                continue
            opts.append((a, None))
        else:
            args.append(a)
        i += 1
    for o, _ in opts:
        if o not in ("--jobs", "--format", "--verbose"):
            raise Fail(f"unknown option: {o}")
    for o, v in opts:
        if o == "--jobs" and (v is None or t_count(1, 64)(v) is None):
            raise Fail("--jobs needs a whole number from 1 to 64")
    fmt = None
    for o, v in opts:
        if o == "--format":
            if v not in ("text", "csv", "json"):
                raise Fail("--format needs text, csv or json")
            fmt = v
    if not args:
        raise Fail("no command")
    cmd = args[0]
    if cmd not in COMMANDS:
        raise Fail(f"unknown command: {cmd}")
    if fmt is not None and cmd not in ("compare", "find", "report", "history"):
        raise Fail(f"--format does not go with {cmd}")
    if len(args) - 1 != COMMANDS[cmd]:
        raise Fail(f"{cmd} needs {COMMANDS[cmd]} arguments, got {len(args) - 1}")
    return cmd, args[1:], fmt or "text"

def run(argv, out):
    cmd, args, fmt = parse_args(argv)
    d = args[0]
    P = None
    if cmd != "check":
        P = parse_period(args[1])
        if P is None:
            raise Fail(f"not a period: {args[1]}")
    if cmd == "report" and args[2] not in REPORTS:
        raise Fail(f"unknown report: {args[2]}")
    flt = None
    if cmd == "find":
        try:
            flt = parse_filter(args[2])
        except FilterError as e:
            raise Fail(e.msg)
    D, problems = load(d)
    if problems:
        for rel, n, msg in problems:
            out.append(f"{rel}:{n}: {msg}")
        k = len(problems)
        raise Fail("1 problem in the input" if k == 1 else f"{k} problems in the input")
    if cmd == "check":
        out.append("ok")
        out += [f"{k} {v}" for k, v in D.counts]
        return
    a = None
    if cmd in ("invoice", "explain", "compare", "history"):
        a = args[2]
        if a not in D.accounts:
            raise Fail(f"no such account: {a}")
    by, periods = all_invoices(D, P)
    invs = periods.get(P, [])
    S = pfirst(pnext(P))
    inP = [r for r in D.allusage if pof(r["on"]) == P]

    if cmd == "bill":
        od = os.path.join(d, "out", ptext(P))
        itext, jtext = [], []
        for i, inv in enumerate(invs):
            if i:
                itext.append("---")
            itext += render_invoice(D, inv)
            jtext += journal(D, inv)
        try:
            os.makedirs(od, exist_ok=True)
        except OSError:
            raise Fail(f"cannot write out/{ptext(P)}/invoices.txt")
        for name, lines in (("invoices.txt", itext), ("journal.txt", jtext)):
            try:
                with open(os.path.join(od, name), "w") as f:
                    f.write("".join(l + "\n" for l in lines))
            except OSError:
                raise Fail(f"cannot write out/{ptext(P)}/{name}")
        def s(f):
            return money(sum(f(i) for i in invs))
        out += [f"period {ptext(P)}", f"invoices {len(invs)}", f"subtotal {s(lambda i: i['subtotal'])}",
                f"discounts {s(lambda i: sum(x for _, x in i['discounts']))}", f"tax {s(lambda i: i['tax'] or 0)}",
                f"total {s(lambda i: i['total'])}", f"credit {s(lambda i: i['credit'])}", f"due {s(lambda i: i['due'])}",
                f"unrated {sum(1 for r in inP if unrated(D, r))}"]
    elif cmd in ("invoice", "explain"):
        inv = by[a].get(P)
        if inv is None:
            raise Fail(f"no invoice for {a} in {ptext(P)}")
        out += render_invoice(D, inv) if cmd == "invoice" else render_explain(inv)
    elif cmd == "compare":
        b, c = by[a].get(pprev(P)), by[a].get(P)
        if b is None and c is None:
            raise Fail(f"no invoice for {a} in {ptext(P)}")
        def vals(inv):
            v = {}
            if inv is None:
                return v
            for l in inv["lines"]:
                key = {"fee": (0, f"fee {l['plan']}"), "usage": (1, f"usage {l['plan']}/{l.get('meter')}"),
                       "minimum": (2, f"minimum {l['plan']}"), "extra": (3, "extra")}[l["kind"]]
                v[key] = v.get(key, 0) + l["amount"]
            v[(4, "discounts")] = -sum(x for _, x in inv["discounts"])
            v[(5, "tax")] = inv["tax"] or 0
            v[(6, "credit")] = -inv["credit"]
            v[(7, "due")] = inv["due"]
            return v
        vb, vc = vals(b), vals(c)
        keys = sorted(set(vb) | set(vc) | {(7, "due")}, key=lambda k: (k[0], k[1].encode()))
        rows = []
        for k in keys:
            x, y = vb.get(k, 0), vc.get(k, 0)
            if x == 0 and y == 0 and k[1] != "due":
                continue
            ch = money(y - x)
            if y - x > 0 and fmt == "text":
                ch = "+" + ch
            rows.append([T(k[1]), N(money(x)), N(money(y)), N(ch)])
        out += emit_table(fmt, ["line", "before", "after", "change"], rows, [False, True, True, True])
    elif cmd == "find":
        hit = [i for i in invs if match(D, flt, i)]
        rows = [[T(i["number"]), T(i["account"]), T(D.accounts[i["account"]]["region"]), N(len(i["lines"])),
                 N(money(i["subtotal"])), N(money(i["total"])), N(money(i["due"]))] for i in hit]
        total = [T("total"), None, None, N(sum(len(i["lines"]) for i in hit)), N(money(sum(i["subtotal"] for i in hit))),
                 N(money(sum(i["total"] for i in hit))), N(money(sum(i["due"] for i in hit)))]
        out += emit_table(fmt, ["number", "account", "region", "lines", "subtotal", "total", "due"], rows,
                          [False, False, False, True, True, True, True], total)
    elif cmd == "report":
        kind = args[2]
        if kind == "revenue":
            agg = {}
            for inv in invs:
                for l in inv["lines"]:
                    r = agg.setdefault(l["plan"] or "", dict(acc=set(), fee=0, usage=0, extra=0))
                    r["acc"].add(inv["account"])
                    r[{"fee": "fee", "usage": "usage", "minimum": "usage", "extra": "extra"}[l["kind"]]] += l["amount"]
            rows = []
            for k in sorted(agg, key=lambda s: s.encode()):
                r = agg[k]
                rows.append([T(k) if k else None, N(len(r["acc"])), N(money(r["fee"])), N(money(r["usage"])),
                             N(money(r["extra"])), N(money(r["fee"] + r["usage"] + r["extra"]))])
            tf, tu, te = (sum(r[x] for r in agg.values()) for x in ("fee", "usage", "extra"))
            total = [T("total"), N(len(invs)), N(money(tf)), N(money(tu)), N(money(te)), N(money(tf + tu + te))]
            out += emit_table(fmt, ["plan", "accounts", "fees", "usage", "extra", "total"], rows, [False] + [True] * 5, total)
        elif kind == "usage":
            agg = {}
            for r in inP:
                x = agg.setdefault(r["meter"], dict(rec=0, q=0, b=0, amt=0, un=0))
                x["rec"] += 1
                x["un"] += 1 if unrated(D, r) else 0
            for inv in invs:
                for l in inv["lines"]:
                    if l["kind"] == "usage":
                        x = agg.setdefault(l["meter"], dict(rec=0, q=0, b=0, amt=0, un=0))
                        x["q"] += l["qty"]
                        x["b"] += l["billable"]
                        x["amt"] += l["amount"]
            rows = [[T(k), N(x["rec"]), N(x["q"]), N(x["b"]), N(money(x["amt"])), N(x["un"])]
                    for k, x in sorted(agg.items(), key=lambda kv: kv[0].encode())]
            total = [T("total"), N(sum(x["rec"] for x in agg.values())), None, None,
                     N(money(sum(x["amt"] for x in agg.values()))), N(sum(x["un"] for x in agg.values()))]
            out += emit_table(fmt, ["meter", "records", "quantity", "billable", "amount", "unrated"], rows, [False] + [True] * 5, total)
        elif kind == "tax":
            agg = {}
            for inv in invs:
                acc = D.accounts[inv["account"]]
                x = agg.setdefault(acc["region"], dict(taxable=0, exempt=0, tax=0))
                x["exempt" if acc["exempt"] else "taxable"] += inv["taxable"]
                x["tax"] += inv["tax"] or 0
            rows = []
            for k in sorted(agg, key=lambda s: s.encode()):
                x, tx = agg[k], D.taxes.get(k)
                rows.append([T(k), T(tx["name"]) if tx else None, T(pct(tx["rate"])) if tx else None,
                             N(money(x["taxable"])), N(money(x["exempt"])), N(money(x["tax"]))])
            total = [T("total"), None, None] + [N(money(sum(x[f] for x in agg.values()))) for f in ("taxable", "exempt", "tax")]
            out += emit_table(fmt, ["region", "name", "rate", "taxable", "exempt", "tax"], rows,
                              [False, False, True, True, True, True], total)
        elif kind == "aging":
            rows = []
            tot = [0] * 6
            for a2 in sorted(by, key=lambda s: s.encode()):
                if not any(q <= P for q in by[a2]):
                    continue
                _, st, prepaid, stage, _ = standing(D, a2, by[a2], P)
                b = [0] * 5
                for inv, opn, dl in st:
                    b[bucket(dl)] += opn
                b.append(prepaid)
                tot = [x + y for x, y in zip(tot, b)]
                rows.append([T(a2)] + [N(money(x)) for x in b] + [T(stage)])
            total = [T("total")] + [N(money(x)) for x in tot] + [None]
            out += emit_table(fmt, ["account", "current", "1-30", "31-60", "61-90", "over 90", "prepaid", "stage"], rows,
                              [False] + [True] * 6 + [False], total)
        else:
            rows = []
            for al in sorted(D.alerts, key=lambda x: x["id"].encode()):
                recs = sorted((r for r in inP if r["account"] == al["account"] and r["meter"] == al["meter"]),
                              key=lambda r: (r["on"], r["idx"]))
                s, reached = 0, None
                for r in recs:
                    s += r["qty"]
                    if reached is None and s > al["above"]:
                        reached = r["on"]
                if reached:
                    rows.append([T(al["id"]), T(al["account"]), T(al["meter"]), N(al["above"]), T(reached), N(s)])
            out += emit_table(fmt, ["alert", "account", "meter", "above", "reached", "quantity"], rows,
                              [False, False, False, True, False, True])
    elif cmd == "history":
        acc = D.accounts[a]
        items = []
        for q, inv in by[a].items():
            items.append((inv["issued"], 0, 0, ("invoice", inv)))
        cur = None
        for n, e in enumerate(D.events.get(a, [])):
            k = e["kind"]
            if k == "subscribe":
                cur = dict(plan=e["plan"], seats=e.get("seats", 1))
                det = f"{cur['plan']}, " + ("1 seat" if cur["seats"] == 1 else f"{cur['seats']} seats")
                t = D.plans[e["plan"]]["trial"]
                if t > 0:
                    det += f", trial to {e['on'] + timedelta(days=t - 1)}"
            elif k == "change":
                cur = dict(plan=e.get("plan", cur["plan"]), seats=e.get("seats", cur["seats"]))
                det = f"{cur['plan']}, " + ("1 seat" if cur["seats"] == 1 else f"{cur['seats']} seats")
            elif k == "cancel":
                det = cur["plan"]
            elif k == "redeem":
                det = e["coupon"]
            elif k == "credit":
                det = e.get("note")
            elif k == "extra":
                det = e["text"]
            else:
                det = None
            if e["on"] <= S:
                items.append((e["on"], 1, n, (k, e, det)))
        items.sort(key=lambda x: x[:3])
        rows, bal = [], 0
        for dt, _, _, it in items:
            if it[0] == "invoice":
                inv = it[1]
                bal += inv["due"]
                rows.append([T(dt), T("invoice"), T(inv["number"]), N(money(inv["due"])), N(money(bal))])
            else:
                k, e, det = it
                amt = None
                if k in ("credit", "extra"):
                    amt = N(money(e["amount"]))
                elif k == "payment":
                    amt = N(neg(e["amount"]))
                    bal -= e["amount"]
                rows.append([T(dt), T(k), T(det) if det is not None else None, amt, N(money(bal))])
        out += emit_table(fmt, ["date", "event", "detail", "amount", "balance"], rows, [False, False, False, True, True],
                          above=[f"account  {acc['id']} ({acc['name']})", ""])
    elif cmd == "remind":
        letters = []
        for a2 in sorted(by, key=lambda s: s.encode()):
            _, st, _, stage, most = standing(D, a2, by[a2], P)
            if stage == "ok":
                continue
            acc = D.accounts[a2]
            late = [(inv, o, dl) for inv, o, dl in st if o > 0 and dl > 0]
            tot = money(sum(o for _, o, _ in late))
            nd = "1 day" if most == 1 else f"{most} days"
            if stage == "reminder":
                para = (f"Dear {acc['name']}, {tot} of your account is past the day it was payable. "
                        "If you have paid in the last few days, please ignore this letter.")
            elif stage == "warning":
                para = (f"Dear {acc['name']}, {tot} of your account is up to {nd} late. "
                        f"Please pay it by {S + timedelta(days=14)} to keep your plan running.")
            else:
                para = (f"Dear {acc['name']}, {tot} of your account is up to {nd} late. Your plan will be suspended on "
                        f"{S + timedelta(days=7)} unless the full amount reaches us before that day.")
            rows = [[T(inv["number"]), T(inv["payable"]), N(dl), N(money(o))] for inv, o, dl in late]
            rows.append([T("total"), None, None, N(tot)])
            letters.append([f"To: {acc['id']} ({acc['name']})", f"Date: {S}", ""] + wrap(para) + [""] +
                           table_text(["invoice", "payable", "days late", "open"], rows, [False, False, True, True]))
        if not letters:
            out.append("no reminders")
        for i, l in enumerate(letters):
            if i:
                out.append("---")
            out += l

def main():
    out = []
    try:
        run(sys.argv[1:], out)
        status = 0
    except Fail as e:
        sys.stderr.write(f"error: {e}\n")
        status = 1
    sys.stdout.write("".join(l + "\n" for l in out))
    return status

if __name__ == "__main__":
    sys.exit(main())
