#!/usr/bin/env python3
"""Measures how the time `agl check` needs per line grows with the program.

    bench/check_growth.py --agl AGL [--runs N] [--sizes 10000,100000]
                          [--out results.json] [--label key=value] [--judge]
                          [--keep DIR]

It writes one AGL package per size, made to look like application code, and
times `agl check` on each. The bar: time per line at 100,000 lines at most
1.5 times that at 10,000; over 3 times is a reason to stop. The report says
where the ratio stands; only --judge enforces it.

--judge: the report also says whether the run holds, and the exit status is 1
when a ratio it gives, cold or edited, is over the bar, or when one of the two
is missing. Fewer than five rounds, or other sizes than the bar's, are a note
that this is not a gate run, and fail nothing.

The program. Packages of 8 modules, each module in a directory of its own,
over 6 hand-written core modules that most others import. A module is 1 to 6
parts (a record and its methods, a state enum, an interface and its types, a
parser and its error type, ...) and one part that calls what the module
imports. The parts are dealt from a deck that holds each template equally
often, and each draws its own field, variant, branch and statement counts, so
two instances differ in shape and not only in names. A larger program has
more modules, never larger ones: module i is the same text at every size, so
a small program is a prefix of a large one. Everything follows from SEED.

Per size it records, as the median over the rounds with every round under
`rounds`, the wall seconds, CPU seconds (user + system) and peak resident
memory of

- cold: a check with a new, empty cache directory;
- edited: a check after a new one-line edit in a function body of one
  ordinary module, with the cache the check before it left.

The sizes take turns round by round, so load on the machine hits them alike.
A package of one small file is timed too: that is the fixed cost of starting
`agl`, which is a larger share of a small program and so flatters the ratio.

The cache is AGL_CACHE_DIR in a temporary directory, never the user's own.
After the cache is filled, a check with no edit must leave its file untouched
(every entry was accepted, so nothing was written) and each edited check must
replace it. `agl` keeps no cache under 64 KiB of source: edited is then "-".

--keep DIR writes the programs to DIR/lines-<size>, checks each once, prints
the paths and stops without timing, for a profiler.

Exit status 0 when every program was written and every check was clean,
whatever the ratio but for --judge; 1 when one was not; 2 for a usage error.
"""

import argparse
import functools
import json
import os
import platform
import random
import shutil
import statistics
import string
import subprocess
import sys
import tempfile
import time
from pathlib import Path

SEED = "agl-growth-1"
BAR, STOP = 1.5, 3.0
# What the bar is measured on.
SIZES, LEAST_ROUNDS = [10_000, 100_000], 5
WIDTH = 100
MODULES_PER_FEATURE = 8
# Parts per module, dealt anew to every block of modules.
PART_COUNTS = [1, 1, 2, 2, 2, 3, 3, 3, 3, 3, 4, 4, 4, 4, 4, 4, 4, 5, 5, 5, 5, 5, 6, 6]
# A module with more parts than this has a second file.
PARTS_PER_FILE = 4
MAX_LINES = 1_000_000
# The least source `agl` keeps a cache for (crates/agl/src/cache.rs).
CACHED_FROM = 64 * 1024
MANIFEST = '[package]\nname = "app"\nversion = "0.1.0"\nedition = "2027"\n'
TINY = """module app

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print("hello")
}
"""


class Failed(Exception):
    """A program could not be written or its check was not clean."""


def die(msg):
    print(f"check_growth.py: {msg}", file=sys.stderr)
    sys.exit(2)


# ---------------------------------------------------------------- vocabulary

AREAS = """billing catalog shipping returns payroll claims booking fleet
support loyalty tax warehouse pricing identity search reporting clinic
library ticketing metering permits auction farming recruiting""".split()
ASPECTS = """intake review export sync planning archive approval matching
routing alerts history quotas batch portal rules scoring transfers audits
imports forecast settlement capacity onboarding renewal retention sampling
staging""".split()
ENTITIES = """account address asset badge batch bill branch budget campaign
cargo carrier case channel charge clinic contract coupon courier credit
customer deposit device dispute driver employee event expense facility feed
fee folder form freight grant group guest holiday incident invoice item
journal label lease ledger license lot meal member merchant meter mission
notice offer office order owner parcel partner patient payment payout permit
plan policy pool product profile project quote receipt record refund region
rental""".split()
ROLES = """board book calendar catalog checker clerk column counter
dashboard desk diary digest directory draft drawer editor engine feed_reader
file_list finder flow folio gate grid guard guide handler history index
inbox ladder layout loader log_book manager map_view matrix mixer model
monitor notebook outbox packer page panel picker planner poster printer
queue reader register relay resolver roster router runner scale schedule
screen sheet shelf sorter store summary table tracker tray vault viewer
watcher window worker""".split()
NOUNS = """Allowance Anchor Appointment Asset Badge Basket Batch Beacon
Bracket Bundle Cabinet Campaign Carton Charter Circuit Clause Cluster Column
Contact Corridor Cohort Crate Cycle Delivery Depot Dossier Easement Envelope
Escrow Estimate Exhibit Fixture Forecast Fragment Gauge Handle Harbor
Holding Inspection Installment Itinerary Junction Kiosk Lane Layer Levy
Locker Mandate Manifest Marker Meeting Milestone Module Notice Outlet Packet
Pallet Passage Pattern Pledge Portion Premium Profile Quota Rebate Referral
Reserve Roster Route Sample Segment Session Shipment Signal Slot Sponsor
Station Statement Stipend Subscription Surcharge Survey Tariff Template
Tenant Terminal Territory Token Tranche Treaty Vehicle Vendor Venue Voucher
Waiver Warrant Workshop Zone""".split()
VARIANTS = """Accepted Active Adjusted Approved Archived Assigned Awaiting
Backordered Blocked Booked Bounced Capped Certified Claimed Cleared Closed
Collected Confirmed Contested Converted Counted Deferred Delayed Delegated
Delivered Denied Disabled Dispatched Draft Dropped Enrolled Escalated
Estimated Exempt Expired Flagged Forwarded Frozen Granted Grouped Handled
Held Idle Imported Inspected Invoiced Isolated Issued Joined Lapsed Linked
Listed Loaded Locked Logged Merged Metered Missed Moved Muted Notified
Offered Opened Overdue Packed Paused Pending Planned Posted Prepared
Processed Promoted Quoted Rated Received Recorded Refunded Rejected Released
Renewed Reopened Reserved Resolved Restored Retired Returned Reviewed
Revoked Routed Scheduled Scored Sealed Settled Shipped Signed Skipped Split
Staged Stalled Started Stored Submitted Suspended Tagged Tested Transferred
Trimmed Unlisted Updated Validated Verified Voided Waived Weighed""".split()
INT_FIELDS = """amount attempts balance capacity credits deposit distance
duration floors grams height hours margin minutes offset pages points
quantity rank seats units volume weight width""".split()
TEXT_FIELDS = """agent building city color comment country currency email
language origin owner phone reference sector status_note street supplier
title""".split()
FLAG_FIELDS = "archived billable fragile insured internal locked taxable urgent verified".split()
CITIES = """amber birch cedar coral delta ember flint grove hazel ivory
jasper lotus maple north olive pearl quartz river slate tulip umber violet
willow zinc""".split()


def spread_index(i, n, step):
    """A permutation of range(n), for a step that shares no factor with n."""
    return i * step % n


def leaf_name(i):
    n = spread_index(i, len(ENTITIES) * len(ROLES), 1009)
    return f"{ENTITIES[n // len(ROLES)]}_{ROLES[n % len(ROLES)]}"


def feature_name(i):
    n = spread_index(i, len(AREAS) * len(ASPECTS), 137)
    return f"{AREAS[n // len(ASPECTS)]}_{ASPECTS[n % len(ASPECTS)]}"


# ------------------------------------------------------------------- writing


def fill(text, /, **names):
    """`text` with each $name replaced; AGL has no `$` of its own."""
    return string.Template(text.strip("\n")).substitute(names)


def fit(indent, head, items, tail):
    """A bracketed list as `agl fmt` lays it out: on one line when it fits."""
    pad = " " * indent
    flat = pad + head + ", ".join(items) + tail
    if len(flat.rstrip()) <= WIDTH:
        return flat
    lines = [pad + head.rstrip()]
    lines += [f"{pad}  {item}," for item in items]
    return "\n".join([*lines, pad + tail.lstrip()])


def atom(header, body):
    """A function whose body is one literal or name: on one line when it fits."""
    flat = f"{header} {{ {body} }}"
    return flat if len(flat) <= WIDTH else f"{header} {{\n  {body}\n}}"


def quoted(items):
    return ", ".join(f'"{s}"' for s in items)


class File:
    def __init__(self):
        self.imports = set()
        self.items = []

    def text(self, module):
        std = sorted(i for i in self.imports if i.startswith("std."))
        app = sorted(i for i in self.imports if not i.startswith("std."))
        head = "".join(f"import {i}\n" for i in [*std, *app])
        return f"module {module}\n\n" + (head + "\n" if head else "") + "\n\n".join(self.items) + "\n"


class Module:
    """One module while its parts are written. `exports` holds what others
    may call: (kind, names), one per part."""

    def __init__(self, path, index):
        self.path = path
        self.leaf = path.rsplit(".", 1)[-1]
        self.rng = random.Random(f"{SEED}:{index}")
        self.files = [File()]
        self.at = 0
        self.tests = File()
        self.exports = []
        self.nouns = self.rng.sample(NOUNS, len(NOUNS))
        self.variants = self.rng.sample(VARIANTS, len(VARIANTS))

    def noun(self):
        """A noun no other part of the module uses: (Type, function) spelling."""
        n = self.nouns.pop()
        return n, n.lower()

    def add(self, *items):
        self.files[self.at].items += items

    def use(self, module):
        self.files[self.at].imports.add(module)

    def test(self, name, *lines):
        body = "\n".join(f"  {line}" for line in lines)
        self.tests.items.append(f"fn test_{name}(t: Test) {{\n{body}\n}}")

    def export(self, kind, **names):
        self.exports.append((kind, names))


# --------------------------------------------------------------------- parts
# Each writes one part of a module: its items, at times a test whose expected
# values are worked out here, and one export.


def part_record(m):
    """A record, its constructor and a few methods."""
    r = m.rng
    N, n = m.noun()
    ints = r.sample(INT_FIELDS, r.randint(2, 5))
    texts = r.sample(TEXT_FIELDS, r.randint(1, 3))
    flags = r.sample(FLAG_FIELDS, r.randint(0, 2))
    fields = ["id: Int", *(f"{f}: Int" for f in ints), *(f"{f}: String" for f in texts)]
    fields += [f"{f}: Bool" for f in flags]
    m.add(f"/// One {n} as the {m.leaf.replace('_', ' ')} keeps it.\n"
          + fit(0, f"pub type {N} = {{ ", fields, " }"))
    scale = [r.randint(2, 9) for _ in ints]
    args = ["id: id", *(f"{f}: id * {k}" for f, k in zip(ints, scale))]
    args += [f'{f}: f"{r.choice(CITIES)} {{id}}"' for f in texts]
    args += [f"{f}: id > {r.randint(2, 90)}" for f in flags]
    m.add(f"/// A new {n} with the usual starting values.\n"
          f"pub fn {N}.starting(id: Int) -> {N} {{\n" + fit(2, f"{N}(", args, ")") + "\n}")
    load = [r.randint(2, 5) for _ in ints]
    m.add(f"pub fn {N}.load(self) -> Int {{\n  "
          + " + ".join(f"self.{f} * {k}" for f, k in zip(ints, load)) + "\n}")
    a, b = ints[0], ints[1]
    if r.random() < 0.6:
        cap = r.randint(100, 900)
        m.add(fill("""
fn $N.raise_$a(mut self, by: Int) {
  let raised = self.$a + by
  if raised > $cap {
    self.$a = $cap
    self.$b = self.$b + raised - $cap
  } else {
    self.$a = raised
  }
}""", N=N, a=a, b=b, cap=cap))
    if r.random() < 0.5:
        m.add(fill("""
fn $N.renamed(self, $s: String) -> $N {
  $N($s: $s.trim(), ..self)
}""", N=N, s=texts[0]))
    if r.random() < 0.6:
        checks = []
        for f in ints[: r.randint(1, len(ints))]:
            checks += [f"  if self.{f} < {r.randint(0, 3)} {{", f'    found.push("{f} is too low")', "  }"]
        for f in texts[: r.randint(0, len(texts))]:
            checks += [f"  if self.{f}.is_empty() {{", f'    found.push("{f} is missing")', "  }"]
        m.add(f"/// What stands in the way of using this {n}, in field order.\n"
              f"fn {N}.problems(self) -> List<String> {{\n  var found: List<String> = []\n"
              + "\n".join(checks) + "\n  return found\n}")
    if r.random() < 0.6:
        m.add(atom(f"pub fn {N}.show(self) -> String",
                   f'f"{n} {{self.id}}: {{self.{texts[0]}}}, {a} {{self.{a}}}"'), f"impl Show for {N}")
    seed = r.randint(2, 40)
    want = sum(seed * k * w for k, w in zip(scale, load))
    m.test(f"{n}_load", f"let first = {N}.starting({seed})", f"t.equal(first.load(), want: {want})")
    m.export("record", type=N)


def part_state(m):
    """An enum of states, some with a payload, and matches over it."""
    r = m.rng
    N, n = m.noun()
    N += "State"
    count = r.randint(3, 8)
    names = [m.variants.pop() for _ in range(count)]
    # No payload, or a list of fields; the first two states are plain.
    shapes = [[], []] + [r.choice([[], ["since: Int"], ["reason: String"], ["by: String", "day: Int"]])
                         for _ in names[2:]]
    full = [v + (f"({', '.join(s)})" if s else "") for v, s in zip(names, shapes)]
    if any(shapes):
        m.add(f"/// Where a {n} stands.\npub type {N} =\n" + "\n".join(f"  | {v}" for v in full))
    else:
        m.add(f"/// Where a {n} stands.\npub type {N} = | " + " | ".join(full))

    def pattern(i, keep):
        s = shapes[i]
        if not s:
            return names[i]
        if len(s) == 1:
            return f"{names[i]}({s[0].split(':')[0] if keep else '_'})"
        return f"{names[i]}(by, day)" if keep else f"{names[i]}(by: _, ..)"

    arms = []
    for i, v in enumerate(names):
        word = v.lower()
        if len(shapes[i]) == 2:
            arms.append(f'    {pattern(i, True)} => f"{word} by {{by}} on day {{day}}",')
        elif shapes[i]:
            name = shapes[i][0].split(":")[0]
            arms.append(f'    {pattern(i, True)} => f"{word}, {name} {{{name}}}",')
        else:
            arms.append(f'    {v} => "{word}",')
    m.add(f"pub fn {N}.label(self) -> String {{\n  match self {{\n" + "\n".join(arms) + "\n  }\n}")
    if r.random() < 0.7:
        open_ = [i for i in range(count) if i == 0 or r.random() < 0.4][: count - 1]
        arms = [f"    {pattern(i, False)} => true," for i in open_] + ["    _ => false,"]
        m.add(f"/// Whether the {n} can still change.\nfn {N}.is_open(self) -> Bool {{\n  match self {{\n"
              + "\n".join(arms) + "\n  }\n}")
    values = {"since: Int": "since: 1", "reason: String": 'reason: "none"', "by: String": 'by: "desk"',
              "day: Int": "day: 1"}

    def built(i):
        s = shapes[i]
        if len(s) == 1:
            return f"{names[i]}({values[s[0]].split(': ')[1]})"
        return names[i] + (f"({', '.join(values[f] for f in s)})" if s else "")

    base = r.choice([1, 10, 100])
    arms = [f"    {base + i} => Some({built(i)})," for i in range(count)] + ["    _ => None,"]
    m.add(f"/// The state stored under `code`.\npub fn {n}_from_code(code: Int) -> Option<{N}> {{\n"
          "  match code {\n" + "\n".join(arms) + "\n  }\n}")
    if r.random() < 0.6:
        arms = []
        for i in range(count - 1):
            to = r.randrange(i + 1, count)
            if to < count - 1 and not shapes[to] and not shapes[count - 1] and r.random() < 0.6:
                arms.append(f"    {pattern(i, False)} => if urgent {{ {built(count - 1)} }} else {{ {built(to)} }},")
            else:
                arms.append(f"    {pattern(i, False)} => {built(to)},")
        arms.append("    done => done,")
        if any("if urgent" in a for a in arms):
            m.add(f"fn {N}.advanced(self; urgent: Bool) -> {N} {{\n  match self {{\n" + "\n".join(arms) + "\n  }\n}")
        else:
            m.add(f"fn {N}.advanced(self) -> {N} {{\n  match self {{\n" + "\n".join(arms) + "\n  }\n}")
    m.test(f"{n}_codes", f"let found = {n}_from_code({base}).map(fn(state) {{ state.label() }})",
           f't.equal(found, want: Some("{names[0].lower()}"))',
           f"t.check(that: {n}_from_code({base + count}).is_none(), reason: \"past the last code\")")
    m.export("state", type=N, make=f"{n}_from_code", plain=names[:2], count=count,
             one=[v for v, s in zip(names, shapes) if len(s) == 1])


def part_generic(m):
    """A generic container with methods that take functions."""
    r = m.rng
    N, n = m.noun()
    extra = r.choice([None, "dropped", "refused"])
    fields = ["items: List<T>", "limit: Int"] + ([f"{extra}: Int"] if extra else [])
    m.add(f"/// At most `limit` items, oldest first.\npub type {N}<T> = {{ {', '.join(fields)} }}")
    args = "items: [], limit: limit" + (f", {extra}: 0" if extra else "")
    m.add(f"pub fn empty_{n}<T>(limit: Int) -> {N}<T> {{\n  {N}({args})\n}}")
    if extra:
        m.add(fill("""
pub fn $N<T>.offer(mut self, item: T) -> Bool {
  if self.items.len() >= self.limit {
    self.$extra = self.$extra + 1
    return false
  }
  self.items.push(item)
  return true
}""", N=N, extra=extra))
    else:
        m.add(fill("""
pub fn $N<T>.offer(mut self, item: T) -> Bool {
  let room = self.items.len() < self.limit
  if room {
    self.items.push(item)
  }
  return room
}""", N=N))
    pieces = [
        fill("""
pub fn $N<T>.converted<U>(self, change: fn(T) -> U) -> List<U> {
  self.items.map(change)
}""", N=N),
        fill("""
/// The item with the highest score, the oldest of those that tie.
fn $N<T>.best_by(self, score: fn(T) -> Int) -> Option<T> {
  var best: Option<T> = None
  var top = 0
  for item in self.items {
    let points = score(item)
    if best.is_none() || points > top {
      best = Some(item)
      top = points
    }
  }
  return best
}""", N=N),
        fill("""
fn $N<T>.split_by(self, keep: fn(T) -> Bool) -> (List<T>, List<T>) {
  var kept: List<T> = []
  var others: List<T> = []
  for item in self.items {
    if keep(item) {
      kept.push(item)
    } else {
      others.push(item)
    }
  }
  return (kept, others)
}""", N=N),
        fill("""
fn largest_in_$n<T: Ord>(group: $N<T>) -> Option<T> {
  group.items.sort().last()
}""", N=N, n=n),
    ]
    m.add(*r.sample(pieces, r.randint(1, 4)))
    m.use("std.string")
    sep = r.choice([", ", "; ", " / ", " > "])
    m.add(fill("""
fn listed_$n<T: Show>(group: $N<T>; title: String) -> String {
  let shown = group.items.map(fn(item) { f"{item}" })
  let joined = string.join(shown, separator: "$sep")
  return f"{title}: {joined}"
}""", N=N, n=n, sep=sep))
    limit = r.randint(2, 6)
    count = r.randint(limit, limit + 4)
    m.add(fill("""
/// How many of the first `count` numbers a $n of $limit has room for.
pub fn ${n}_room(count: Int) -> Int {
  var group: $N<Int> = empty_$n($limit)
  var taken = 0
  for i in 0..<count {
    if group.offer(i * $k) {
      taken = taken + 1
    }
  }
  return taken
}""", N=N, n=n, limit=limit, k=r.randint(2, 9)))
    m.test(f"{n}_keeps_its_limit", f"t.equal({n}_room({count}), want: {limit})",
           f"t.equal({n}_room(1), want: 1)")
    m.export("int", fn=f"{n}_room")


def part_interface(m):
    """An interface, the types that meet it and a function over any of them."""
    r = m.rng
    N, n = m.noun()
    verb = r.choice(["cost", "charge", "score", "reach"])
    named = r.random() < 0.6
    sig = [f"  /// The {verb} of `units` units.", f"  fn {verb}(self, units: Int) -> Int"]
    if named:
        sig += ["", "  fn caption(self) -> String"]
    m.add(f"pub interface {N}Rule {{\n" + "\n".join(sig) + "\n}")
    kinds = r.sample(["Flat", "Tiered", "Stepped", "Capped", "Banded"], r.randint(2, 4))
    checks = []
    for kind in kinds:
        T = f"{kind}{N}"
        x, y, z = r.randint(2, 30), r.randint(2, 30), r.randint(2, 30)
        u = r.randint(1, 60)
        if kind == "Flat":
            m.add(f"pub type {T} = {{ each: Int }}",
                  f"pub fn {T}.{verb}(self, units: Int) -> Int {{\n  self.each * units\n}}")
            made, want = f"{T}({x})", x * u
        elif kind == "Tiered":
            m.add(f"pub type {T} = {{ low: Int, high: Int, turn: Int }}", fill("""
pub fn $T.$verb(self, units: Int) -> Int {
  if units <= self.turn {
    return units * self.low
  }
  let above = units - self.turn
  return self.turn * self.low + above * self.high
}""", T=T, verb=verb))
            made = f"{T}(low: {x}, high: {y}, turn: {z})"
            want = u * x if u <= z else z * x + (u - z) * y
        elif kind == "Stepped":
            m.add(f"pub type {T} = {{ steps: List<(Int, Int)> }}", fill("""
pub fn $T.$verb(self, units: Int) -> Int {
  var sum = 0
  for (from, each) in self.steps {
    if units > from {
      sum = sum + each * (units - from)
    }
  }
  return sum
}""", T=T, verb=verb))
            made = f"{T}([(0, {x}), ({y}, {z})])"
            want = x * u + (z * (u - y) if u > y else 0)
        elif kind == "Capped":
            m.add(f"pub type {T} = {{ each: Int, most: Int }}", fill("""
pub fn $T.$verb(self, units: Int) -> Int {
  let plain = self.each * units
  return plain.min(self.most)
}""", T=T, verb=verb))
            made, want = f"{T}(each: {x}, most: {y * 10})", min(x * u, y * 10)
        else:
            m.add(f"pub type {T} = {{ base: Int }}", fill("""
pub fn $T.$verb(self, units: Int) -> Int {
  match units {
    0..=9 => self.base,
    10..=49 => self.base + units,
    _ => self.base * 2 + units,
  }
}""", T=T, verb=verb))
            made = f"{T}({x})"
            want = x if u <= 9 else x + u if u <= 49 else x * 2 + u
        if named:
            text = r.choice([f'"{kind.lower()} {n}"', f'f"{kind.lower()} at {{self.{verb}(1)}}"'])
            body = f"{{ {text} }}"
            m.add(f"pub fn {T}.caption(self) -> String {body}")
        m.add(f"impl {N}Rule for {T}")
        checks.append(f"t.equal({made}.{verb}({u}), want: {want})")
    if r.random() < 0.7:
        m.add(fill("""
/// The lowest $verb any of `rules` gives, or 0 without rules.
fn lowest_$n<R: ${N}Rule>(rules: List<R>; units: Int) -> Int {
  guard let Some(first) = rules.first() else {
    return 0
  }
  var low = first.$verb(units)
  for rule in rules {
    low = low.min(rule.$verb(units))
  }
  return low
}""", N=N, n=n, verb=verb))
    if named:
        m.add(fill("""
fn quote_$n<R: ${N}Rule>(rule: R; units: Int) -> String {
  let sum = rule.$verb(units)
  return f"{rule.caption()}: {sum} for {units}"
}""", N=N, n=n, verb=verb))
    m.add(f"pub fn standard_{n}(units: Int) -> Int {{\n  {made}.{verb}(units)\n}}")
    m.test(f"{n}_rules", *checks)
    m.export("int", fn=f"standard_{n}")


def part_parser(m):
    """An error type and functions that return it."""
    r = m.rng
    N, n = m.noun()
    E = f"{N}Error"
    low, high = r.randint(1, 9), r.randint(50, 5000)
    pair = r.random() < 0.5
    variants = [f"Blank{N}", f"Bad{N}(text: String)", f"{N}OutOfRange(value: Int, limit: Int)"]
    arms = [f'    Blank{N} => "no {n} given",', f'    Bad{N}(text) => f"not a {n}: {{text}}",',
            f'    {N}OutOfRange(value, limit) => f"{{value}} is past {{limit}}",']
    if pair:
        variants.append(f"No{N}Separator")
        arms.append(f'    No{N}Separator => "expected two values",')
    m.add(f"/// Why a {n} could not be read.\npub type {E} =\n" + "\n".join(f"  | {v}" for v in variants),
          f"pub fn {E}.explain(self) -> String {{\n  match self {{\n" + "\n".join(arms) + "\n  }\n}")
    m.add(fill("""
/// Reads a $n between $low and $high.
pub fn read_$n(text: String) -> Result<Int, $E> {
  let trimmed = text.trim()
  if trimmed.is_empty() {
    return Err(Blank$N)
  }
  let value = Int.parse(trimmed).ok_or(Bad$N(trimmed))?
  if value < $low {
    return Err(${N}OutOfRange(value: value, limit: $low))
  }
  if value > $high {
    return Err(${N}OutOfRange(value: value, limit: $high))
  }
  return Ok(value)
}""", N=N, n=n, E=E, low=low, high=high))
    if pair:
        sep = r.choice(["-", ":", "/", "x"])
        m.add(fill("""
/// Two of them, written `a${sep}b`, the smaller first.
fn read_${n}_pair(text: String) -> Result<(Int, Int), $E> {
  let parts = text.split("$sep")
  guard let Some(left) = parts.first() else {
    return Err(No${N}Separator)
  }
  guard let Some(right) = parts.get(1) else {
    return Err(No${N}Separator)
  }
  let a = read_$n(left)?
  let b = read_$n(right)?
  return Ok((a.min(b), a.max(b)))
}""", N=N, n=n, E=E, sep=sep))
        m.test(f"reads_{n}_pairs",
               f't.equal(read_{n}_pair("{high}{sep}{low}"), want: Ok(({low}, {high})))',
               f't.equal(read_{n}_pair("{low}"), want: Err(No{N}Separator))')
    if r.random() < 0.6:
        m.add(fill("""
/// The sum of every line that reads, and the lines that do not.
fn total_$n(lines: List<String>) -> (Int, List<String>) {
  var sum = 0
  var problems: List<String> = []
  for (i, line) in lines.enumerate() {
    match read_$n(line) {
      Ok(value) => {
        sum = sum + value
      },
      Err(e) => problems.push(f"line {i + 1}: {e.explain()}"),
    }
  }
  return (sum, problems)
}""", n=n))
    m.test(f"reads_{n}", f't.equal(read_{n}(" {low + 1} "), want: Ok({low + 1}))',
           f't.equal(read_{n}(""), want: Err(Blank{N}))',
           f't.equal(read_{n}("{high + 1}"), want: Err({N}OutOfRange(value: {high + 1}, limit: {high})))')
    m.export("result", fn=f"read_{n}", error=E)


def part_grouping(m):
    """Rows grouped and counted with maps and sets."""
    r = m.rng
    N, n = m.noun()
    key, value = r.choice(TEXT_FIELDS), r.choice(INT_FIELDS)
    m.add(f"type {N}Row = {{ {key}: String, {value}: Int }}")
    m.add(fill("""
/// The sum of `$value` for each `$key`.
fn ${n}_totals(rows: List<${N}Row>) -> Map<String, Int> {
  var totals: Map<String, Int> = Map.from([])
  for row in rows {
    let before = totals.get(row.$key).or(0)
    totals.insert(row.$key, before + row.$value)
  }
  return totals
}""", N=N, n=n, key=key, value=value))
    if r.random() < 0.6:
        m.add(fill("""
fn top_$n(rows: List<${N}Row>; count: Natural) -> List<(String, Int)> {
  let pairs = ${n}_totals(rows).entries()
  let named = pairs.sort_by(fn((name, _)) { name })
  let ranked = named.sort_by(fn((_, sum)) { -sum })
  return ranked.slice(from: 0, to: count)
}""", N=N, n=n))
    if r.random() < 0.6:
        least = r.randint(1, 40)
        m.add(fill("""
fn known_$n(rows: List<${N}Row>) -> Set<String> {
  var seen: Set<String> = Set.from([])
  for row in rows {
    if row.$value < $least {
      continue
    }
    seen.insert(row.$key.lower())
  }
  return seen
}""", N=N, n=n, key=key, value=value, least=least))
    if r.random() < 0.5:
        m.add(fill("""
fn ${n}_by_$key(rows: List<${N}Row>) -> Map<String, List<${N}Row>> {
  var groups: Map<String, List<${N}Row>> = Map.from([])
  for row in rows {
    if !groups.has(row.$key) {
      groups.insert(row.$key, [])
    }
    let _ = groups.update(row.$key, fn(mut group) { group.push(row) })
  }
  return groups
}""", N=N, n=n, key=key))
    names = r.sample(CITIES, r.randint(2, 4))
    rows = [(names[i % len(names)], r.randint(1, 99)) for i in range(r.randint(3, 6))]
    m.add(fit(0, f"let {n}_rows: List<{N}Row> = [", [f'{N}Row({key}: "{a}", {value}: {b})' for a, b in rows], "]"))
    m.add(fill("""
/// The $value on record for `name`.
pub fn ${n}_share(name: String) -> Int {
  ${n}_totals(${n}_rows).get(name).or(0)
}""", n=n, value=value))
    want = sum(b for a, b in rows if a == names[0])
    m.test(f"{n}_totals", f't.equal({n}_share("{names[0]}"), want: {want})',
           f't.equal({n}_share("nowhere"), want: 0)')
    m.export("measure", fn=f"{n}_share")


def part_wording(m):
    """String work: a line format written and read back."""
    r = m.rng
    N, n = m.noun()
    sep, eq = r.choice([(";", "="), (",", ":"), ("|", "="), ("&", "=")])
    m.add(fill("""
/// `{key}$eq{value}` pairs of one line; a piece without `$eq` is skipped.
fn ${n}_pairs(line: String) -> List<(String, String)> {
  var pairs: List<(String, String)> = []
  for piece in line.split("$sep") {
    let halves = piece.split("$eq")
    match (halves.get(0), halves.get(1)) {
      (Some(key), Some(value)) => pairs.push((key.trim(), value.trim())),
      _ => {},
    }
  }
  return pairs
}""", n=n, sep=sep, eq=eq))
    steps = r.sample([
        ('replace(from: " ", to: "_")', lambda s: s.replace(" ", "_")),
        ("lower()", str.lower),
        ('replace(from: "-", to: "_")', lambda s: s.replace("-", "_")),
        ("trim()", str.strip),
        ('replace(from: ".", to: "")', lambda s: s.replace(".", "")),
    ], r.randint(2, 5))
    lines = ["  var out = text"] + [f"  out = out.{call}" for call, _ in steps]
    most = r.randint(8, 24)
    lines += [f"  if out.len() > {most} {{", f"    return out.slice(from: 0, to: {most})", "  }", "  return out"]
    m.add(f"/// The key a {n} is filed under: at most {most} characters.\n"
          f"pub fn {n}_key(text: String) -> String {{\n" + "\n".join(lines) + "\n}")
    if r.random() < 0.6:
        m.use("std.string")
        m.add(fill("""
fn ${n}_line(pairs: List<(String, String)>) -> String {
  let shown = pairs.map(fn((key, value)) { f"{${n}_key(key)}$eq{value}" })
  return string.join(shown, separator: "$sep")
}""", n=n, sep=sep, eq=eq))
    if r.random() < 0.5:
        m.use("std.string")
        m.add(fill("""
fn ${n}_initials(name: String) -> String {
  let letters = name.split(" ")
    .filter(fn(word) { !word.is_empty() })
    .map(fn(word) { word.slice(from: 0, to: 1).upper() })
  return string.concat(letters)
}""", n=n))
        m.test(f"{n}_initials", f't.equal({n}_initials("ada  king lovelace"), want: "AKL")')
    text = f" {r.choice(CITIES).title()} No.{r.randint(2, 99)}-{r.choice(CITIES)}"
    want = text
    for _, step in steps:
        want = step(want)
    m.test(f"{n}_keys", f't.equal({n}_key("{text}"), want: "{want[:most]}")',
           f't.equal({n}_pairs("a{eq}1{sep}b{sep}c{eq}2"), want: [("a", "1"), ("c", "2")])')
    m.export("text", fn=f"{n}_key")


def part_pricing(m):
    """Refined numbers, range patterns and a contract."""
    r = m.rng
    N, n = m.noun()
    top = r.choice([40, 60, 80, 100])
    m.add(f"/// A discount on a {n}, in percent.\ntype {N}Cut = Int in 0..={top}")
    edges = sorted(r.sample(range(5, 400), r.randint(2, 5)))
    cuts = sorted(r.sample(range(1, top), len(edges)))
    arms, low = [], 0
    for edge, cut in zip(edges, cuts):
        arms.append(f"    {low}..={edge} => {cut},")
        low = edge + 1
    m.add(f"fn {n}_cut(units: Int) -> {N}Cut {{\n  match units {{\n" + "\n".join(arms)
          + f"\n    _ => {top},\n  }}\n}}")
    m.add(fill("""
fn ${n}_price(each: Int; units: Int) -> Int
  requires each >= 0
  requires units >= 0
{
  let gross = each * units
  return gross - gross * ${n}_cut(units) / 100
}""", n=n))
    if r.random() < 0.6:
        m.add(fill("""
/// `sum` in `parts` shares that differ by at most one and add up to it.
fn ${n}_shares(sum: Natural; parts: Positive) -> List<Int> {
  let each = sum / parts
  let over = sum % parts
  var shares: List<Int> = []
  for i in 0..<parts {
    shares.push(if i < over { each + 1 } else { each })
  }
  return shares
}""", n=n))
        a, b = r.randint(10, 90), r.randint(2, 5)
        shares = [a // b + (1 if i < a % b else 0) for i in range(b)]
        m.test(f"{n}_shares", f"t.equal({n}_shares({a}, parts: {b}), want: {shares})")
    if r.random() < 0.6:
        m.add(fill("""
fn ${n}_cut_from(text: String) -> Option<${N}Cut> {
  match Int.parse(text) {
    Some(value) => ${N}Cut.of(value),
    None => None,
  }
}""", N=N, n=n))
        m.test(f"{n}_cut_limits", f't.check(that: {n}_cut_from("{top}").is_some(), reason: "the top cut")',
               f't.check(that: {n}_cut_from("{top + 1}").is_none(), reason: "past the top")')
    each = r.randint(3, 80)
    m.add(fill("""
/// What `units` of the standard $n come to.
pub fn ${n}_total(units: Int) -> Int {
  if units < 0 {
    return 0
  }
  return ${n}_price($each, units: units)
}""", n=n, each=each))
    u = r.randint(1, 450)
    cut = next((c for e, c in zip(edges, cuts) if u <= e), top)
    m.test(f"{n}_total", f"t.equal({n}_total({u}), want: {each * u - each * u * cut // 100})",
           f"t.equal({n}_total(-1), want: 0)")
    m.export("int", fn=f"{n}_total")


def part_events(m):
    """A list of events folded into a record through a `mut` parameter."""
    r = m.rng
    N, n = m.noun()
    fields = r.sample(INT_FIELDS, r.randint(2, 4))
    m.add(f"type {N}Tally = {{ {', '.join(f'{f}: Int' for f in fields)}, skipped: Int }}")
    kinds = []
    for f in fields:
        for verb in r.sample(["Added", "Taken", "Fixed"], r.randint(1, 2)):
            kinds.append((f"{N}{f.title()}{verb}", f, verb))
    m.add(f"type {N}Event =\n" + "\n".join(f"  | {v}(by: Int)" for v, _, _ in kinds) + f"\n  | {N}Noise")
    arms = []
    for v, f, verb in kinds:
        if verb == "Added":
            arms.append(f"    {v}(by) => {{\n      tally.{f} = tally.{f} + by\n    }},")
        elif verb == "Fixed":
            arms.append(f"    {v}(by) => {{\n      tally.{f} = by\n    }},")
        else:
            arms += [f"    {v}(by) => {{", f"      if tally.{f} < by {{", "        tally.skipped = tally.skipped + 1",
                     "      } else {", f"        tally.{f} = tally.{f} - by", "      }", "    },"]
    arms.append(f"    {N}Noise => {{\n      tally.skipped = tally.skipped + 1\n    }},")
    m.add(f"fn apply_{n}(tally: mut {N}Tally, event: {N}Event) {{\n  match event {{\n"
          + "\n".join(arms) + "\n  }\n}")
    start = [r.randint(0, 50) for _ in fields]
    values = ", ".join(f"{f}: {v}" for f, v in zip(fields, start))
    m.add(fill("""
fn replay_$n(events: List<${N}Event>) -> ${N}Tally {
  var tally = ${N}Tally($values, skipped: 0)
  for event in events {
    apply_$n(mut tally, event)
  }
  return tally
}""", N=N, n=n, values=values))
    state, skipped, script = dict(zip(fields, start)), 0, []
    for v, f, verb in r.sample(kinds, len(kinds)):
        by = r.randint(1, 60)
        script.append(f"{v}({by})")
        if verb == "Added":
            state[f] += by
        elif verb == "Fixed":
            state[f] = by
        elif state[f] < by:
            skipped += 1
        else:
            state[f] -= by
    m.add(fit(0, f"let usual_{n}: List<{N}Event> = [", script, "]"))
    m.add(fill("""
/// The $f after the usual events and `extra` that say nothing.
pub fn settled_$n(extra: Int) -> Int {
  var events = usual_$n
  for _ in 0..<extra {
    events.push(${N}Noise)
  }
  let tally = replay_$n(events)
  return tally.$f - tally.skipped
}""", N=N, n=n, f=fields[0]))
    m.test(f"{n}_replay", f"t.equal(settled_{n}(0), want: {state[fields[0]] - skipped})",
           f"t.equal(replay_{n}([]).skipped, want: 0)")
    m.export("int", fn=f"settled_{n}")


def part_rules(m):
    """Functions kept in a list, chosen and composed."""
    r = m.rng
    N, n = m.noun()
    m.add(f"/// A named step of the {n} calculation.\ntype {N}Step = {{ name: String, apply: fn(Int) -> Int }}")
    steps, run = [], []
    for name in r.sample(CITIES, r.randint(3, 7)):
        k = r.randint(2, 40)
        body, step = r.choice([
            (f"n + {k}", lambda v, k=k: v + k),
            (f"n * {k}", lambda v, k=k: v * k),
            (f"n.max({k})", lambda v, k=k: max(v, k)),
            (f"n.min({k * 25})", lambda v, k=k: min(v, k * 25)),
            (f"\n      if n > {k} {{\n        n - {k}\n      }} else {{\n        n\n      }}\n    ", lambda v, k=k: v - k if v > k else v),
        ])
        pad = "" if body.startswith("\n") else " "
        steps.append(f'    {N}Step(name: "{name}", apply: fn(n) {{{pad}{body}{pad}}}),')
        run.append((name, step))
    m.add(f"fn {n}_steps() -> List<{N}Step> {{\n  [\n" + "\n".join(steps) + "\n  ]\n}")
    m.add(fill("""
/// `start` after every step, in order.
pub fn run_$n(start: Int) -> Int {
  ${n}_steps().fold(start, fn(value, step) { (step.apply)(value) })
}""", n=n))
    if r.random() < 0.6:
        m.add(fill("""
fn trace_$n(start: Int) -> List<String> {
  var value = start
  var lines: List<String> = []
  for step in ${n}_steps() {
    let next = (step.apply)(value)
    if next != value {
      lines.push(f"{step.name}: {value} to {next}")
    }
    value = next
  }
  return lines
}""", n=n))
    if r.random() < 0.6:
        m.add(fill("""
fn both_$n(first: fn(Int) -> Int; second: fn(Int) -> Int) -> fn(Int) -> Int {
  fn(value) { second(first(value)) }
}""", n=n), fill("""
fn twice_$n(name: String) -> Option<Int> {
  let step = ${n}_steps().find(fn(s) { s.name == name })?
  let doubled = both_$n(step.apply, second: step.apply)
  return Some(doubled($k))
}""", n=n, k=r.randint(1, 30)))
    start = r.randint(0, 60)
    want = start
    for _, step in run:
        want = step(want)
    m.test(f"{n}_steps", f"t.equal(run_{n}({start}), want: {want})")
    m.export("int", fn=f"run_{n}")


def part_ordering(m):
    """A record with an order of its own, sorted and searched."""
    r = m.rng
    N, n = m.noun()
    keys = r.sample(INT_FIELDS, r.randint(1, 3))
    text = r.choice(TEXT_FIELDS)
    m.add(f"pub type {N}Slot = {{ {', '.join(f'{k}: Int' for k in keys)}, {text}: String }}")
    sign = r.choice(["", "-"])

    def compare(rest, pad):
        k = rest[0]
        left = f"self.{k}.cmp(other.{k})" if sign == "" else f"other.{k}.cmp(self.{k})"
        if len(rest) == 1:
            inner = f"self.{text}.cmp(other.{text})"
        else:
            inner = "{X}"
        out = f"match {left} {{\n{pad}  Equal => {inner},\n{pad}  order => order,\n{pad}}}"
        return out if len(rest) == 1 else out.replace("{X}", compare(rest[1:], pad + "  "))

    order = ", then ".join([*keys, text])
    m.add(f"/// By {order}.\npub fn {N}Slot.cmp(self, other: {N}Slot) -> Ordering {{\n  {compare(keys, '  ')}\n}}",
          f"impl Ord for {N}Slot")
    k = keys[0]
    m.add(fill("""
fn ordered_$n(slots: List<${N}Slot>) -> List<String> {
  slots.sort()
    .map(fn(slot) { slot.$text })
}""", N=N, n=n, text=text))
    if r.random() < 0.6:
        m.add(fill("""
/// The widest step in $k between two neighbours.
fn ${n}_gap(slots: List<${N}Slot>) -> Int {
  let sorted = slots.sort_by(fn(slot) { slot.$k })
  var widest = 0
  for (i, slot) in sorted.enumerate() {
    match sorted.get(i + 1) {
      Some(next) => {
        widest = widest.max(next.$k - slot.$k)
      },
      None => {},
    }
  }
  return widest
}""", N=N, n=n, k=k))
    m.add(fill("""
/// Where `wanted` is, or would go, in `sorted`.
fn ${n}_position(sorted: List<Int>; wanted: Int) -> Int {
  var low = 0
  var high = sorted.len().to_int()
  while low < high {
    let middle = low + (high - low) / 2
    if sorted.get(middle).or(0) < wanted {
      low = middle + 1
    } else {
      high = middle
    }
  }
  return low
}""", n=n))
    marks = sorted(r.sample(range(1, 500), r.randint(4, 9)))
    m.add(f"/// The band `value` falls in, from 0.\npub fn {n}_band(value: Int) -> Int {{\n"
          f"  let marks = {marks}\n  return {n}_position(marks, wanted: value)\n}}")
    v = r.randint(1, 520)
    names = r.sample(CITIES, 3)
    amounts = r.sample(range(1, 90), 3)
    made = ", ".join(f"{x}: 1" for x in keys[1:])
    made = made + ", " if made else ""
    lines = [f'let {w} = {N}Slot({k}: {a}, {made}{text}: "{c}")'
             for w, a, c in zip(["first", "second", "third"], amounts, names)]
    want = [c for a, c in sorted(zip(amounts, names), reverse=sign == "-")]
    m.test(f"{n}_order", *lines, f"t.equal(ordered_{n}([first, second, third]), want: [{quoted(want)}])",
           f"t.equal({n}_band({v}), want: {sum(x < v for x in marks)})")
    m.export("int", fn=f"{n}_band")


def part_tree(m):
    """A recursive type and the walks over it."""
    r = m.rng
    N, n = m.noun()
    ops = r.sample([("Sum", "+", sum), ("Most", "max", max), ("Least", "min", min)], r.randint(1, 3))
    m.add(f"/// A {n} made of smaller ones.\ntype {N}Node =\n  | {N}Leaf(value: Int)\n"
          + "\n".join(f"  | {N}{o}(parts: List<{N}Node>)" for o, _, _ in ops)
          + f"\n  | {N}Named(name: String, inner: List<{N}Node>)")
    arms = [f"    {N}Leaf(value) => value,"]
    for o, how, _ in ops:
        step = "sum + part.value_of()" if how == "+" else f"sum.{how}(part.value_of())"
        first = {"+": "0", "max": "0", "min": "1000000"}[how]
        arms.append(f"    {N}{o}(parts) => parts.fold({first}, fn(sum, part) {{ {step} }}),")
    arms.append(f"    {N}Named(name: _, inner) => inner.fold(0, fn(sum, part) {{ sum + part.value_of() }}),")
    m.add(f"fn {N}Node.value_of(self) -> Int {{\n  match self {{\n" + "\n".join(arms) + "\n  }\n}")
    m.add(f"fn {N}Node.children(self) -> List<{N}Node> {{\n  match self {{\n    {N}Leaf(_) => [],\n"
          + "\n".join(f"    {N}{o}(parts) => parts," for o, _, _ in ops)
          + f"\n    {N}Named(name: _, inner) => inner,\n  }}\n}}")
    if r.random() < 0.7:
        m.add(fill("""
fn ${N}Node.depth(self) -> Int {
  var deepest = 0
  for child in self.children() {
    deepest = deepest.max(child.depth())
  }
  return deepest + 1
}""", N=N))
    if r.random() < 0.6:
        m.add(fill("""
/// The names on the way down, outermost first.
fn ${N}Node.names(self) -> List<String> {
  var found: List<String> = []
  match self {
    ${N}Named(name, inner: _) => found.push(name),
    _ => {},
  }
  for child in self.children() {
    found.append(child.names())
  }
  return found
}""", N=N))
    values = [r.randint(1, 90) for _ in range(r.randint(2, 4))]
    o, _, calc = ops[0]
    leaves = [f"{N}Leaf({v})" for v in values]
    extra = r.randint(1, 50)
    m.add(f"/// The standard {n} with one more part of `extra`.\npub fn {n}_value(extra: Int) -> Int {{\n"
          + fit(2, "let parts = [", leaves, "]") + "\n"
          + fit(2, f'let tree = {N}Named(', [f'name: "{r.choice(CITIES)}"', f"inner: [{N}{o}(parts), {N}Leaf(extra)]"], ")")
          + "\n  return tree.value_of()\n}")
    m.test(f"{n}_value", f"t.equal({n}_value({extra}), want: {calc(values) + extra})")
    m.export("int", fn=f"{n}_value")


def part_effects(m):
    """Functions that print, log and wait, through the capabilities they are passed."""
    r = m.rng
    N, n = m.noun()
    title = f"{n} report for {r.choice(CITIES)}"
    lines = [f'  console.print("{title}")?']
    want = [title]
    names = r.sample(CITIES, r.randint(2, 3))
    rows = [(c, r.randint(1, 99)) for c in names]
    bar = r.randint(20, 80)
    m.add(f"/// Prints one line for each entry, and those over {bar} with a mark.\n" + fill("""
fn print_$n(console: Console, rows: List<(String, Int)>) -> Result<Int, Cancelled> {
$head
  var marked = 0
  for (name, count) in rows {
    if count > $bar {
      console.print(f"* {name} {count}")?
      marked = marked + 1
    } else {
      console.print(f"  {name} {count}")?
    }
  }
  return Ok(marked)
}""", n=n, head="\n".join(lines), bar=bar))
    want += [f"{'*' if v > bar else ' '} {c} {v}" for c, v in rows]
    if r.random() < 0.6:
        m.use("std.time")
        m.add(fill("""
/// Tries `count` times, waiting longer each time, until `ready` says so.
fn await_$n(io: Io, count: Int; ready: fn(Int) -> Bool) -> Result<Bool, Cancelled> {
  for attempt in 0..<count {
    if ready(attempt) {
      io.log.info(f"$n ready after {attempt}")
      return Ok(true)
    }
    io.clock.sleep(time.ms($wait).times(attempt + 1))?
  }
  return Ok(false)
}""", n=n, wait=r.randint(5, 200)))
    if r.random() < 0.6:
        m.use("std.stream")
        m.add(fill("""
fn read_${n}_names(io: Io) -> Result<List<String>, stream.Error | Cancelled> {
  var names: List<String> = []
  while let Some(line) = io.console.read_line()? {
    let name = line.trim()
    if name == "$stop" {
      break
    }
    if !names.contains(name) {
      names.push(name)
    }
  }
  return Ok(names)
}""", n=n, stop=r.choice(["end", "stop", "done", "."])))
    m.add(f'pub fn {n}_heading(name: String) -> String {{ f"{n} for {{name.trim()}}" }}')
    given = ", ".join(f'("{c}", {v})' for c, v in rows)
    m.tests.imports.add("std.testing")
    m.tests.items.append(
        f"fn test_{n}_prints(t: Test) -> Result<(), Cancelled> {{\n"
        f"  let marked = print_{n}(t.io.console, [{given}])?\n"
        f"  t.equal(marked, want: {sum(v > bar for _, v in rows)})\n"
        + fit(2, "t.equal(", ["testing.printed(t.io)", f"want: [{quoted(want)}]"], ")")
        + "\n  return Ok(())\n}")
    m.export("text", fn=f"{n}_heading")


def part_table(m):
    """Constants: a table, limits, and lookups in them."""
    r = m.rng
    N, n = m.noun()
    width = r.randint(1, 3)
    fields = r.sample(INT_FIELDS, width)
    names = r.sample(CITIES, r.randint(4, 8))
    m.add(f"pub type {N}Entry = {{ code: String, {', '.join(f'{f}: Int' for f in fields)} }}")
    rows = [[r.randint(1, 900) for _ in fields] for _ in names]
    entries = [f'{N}Entry(code: "{c}", {", ".join(f"{f}: {v}" for f, v in zip(fields, row))})'
               for c, row in zip(names, rows)]
    m.add(f"/// The {n} table; codes are unique.\n" + fit(0, f"pub let {n}_table: List<{N}Entry> = [", entries, "]"))
    m.add(f"let {n}_fallback: Int = {r.randint(1, 50)}")
    m.add(fill("""
fn find_$n(code: String) -> Option<${N}Entry> {
  ${n}_table.find(fn(entry) { entry.code == code })
}""", N=N, n=n))
    m.add(fill("""
/// The $f of `code`, or the fallback for one the table lacks.
pub fn ${n}_$f(code: String) -> Int {
  match find_$n(code) {
    Some(entry) => entry.$f,
    None => ${n}_fallback,
  }
}""", n=n, f=fields[0]))
    if width > 1:
        m.add(fill("""
fn ${n}_over(limit: Int) -> List<String> {
  var codes: List<String> = []
  for entry in ${n}_table {
    if entry.$f > limit && entry.$g > limit {
      codes.push(entry.code)
    }
  }
  return codes
}""", n=n, f=fields[0], g=fields[1]))
        bar = r.randint(100, 500)
        m.test(f"{n}_over", fit(2, f"t.equal(", [f"{n}_over({bar})", "want: ["
               + quoted(c for c, row in zip(names, rows) if min(row[:2]) > bar) + "]"], ")").strip())
    i = r.randrange(len(names))
    m.test(f"{n}_table", f't.equal({n}_{fields[0]}("{names[i]}"), want: {rows[i][0]})',
           f't.equal({n}_{fields[0]}("none"), want: {n}_fallback)')
    m.export("measure", fn=f"{n}_{fields[0]}")


def part_numbers(m):
    """Loops over numbers: running values, counts by bucket, digits."""
    r = m.rng
    N, n = m.noun()
    base, mod, k = r.randint(3, 40), r.randint(50, 999), r.randint(1, 30)
    m.add(fill("""
/// A check number for `value`, from its decimal digits.
pub fn ${n}_check(value: Int) -> Int {
  var rest = value.abs()
  var sum = $k
  while rest > 0 {
    sum = (sum * $base + rest % 10) % $mod
    rest = rest / 10
  }
  return sum
}""", n=n, k=k, base=base, mod=mod))
    pieces = [
        fill("""
fn ${n}_average(values: List<Int>; span: Positive) -> List<Int> {
  var out: List<Int> = []
  for i in 0..<values.len() {
    let window = values.slice(from: i, to: i + span)
    if window.len() < span {
      break
    }
    out.push(window.fold(0, fn(sum, x) { sum + x }) / span)
  }
  return out
}""", n=n),
        fill("""
/// How many of `values` fall in each run of `size`.
fn ${n}_buckets(values: List<Int>; size: Positive) -> Map<Int, Int> {
  var counts: Map<Int, Int> = Map.from([])
  for value in values {
    if value < 0 {
      continue
    }
    let bucket = value / size
    counts.insert(bucket, counts.get(bucket).or(0) + 1)
  }
  return counts
}""", n=n),
        fill("""
fn ${n}_divisor(a: Int; b: Int) -> Int {
  var x = a.abs()
  var y = b.abs()
  while y != 0 {
    let rest = x % y
    x = y
    y = rest
  }
  return x
}""", n=n),
        fill("""
fn ${n}_ratio(part: Int; whole: Int) -> Float {
  if whole == 0 {
    return 0.0
  }
  let share = part.to_float() / whole.to_float()
  return if share > $most { $most } else { share }
}""", n=n, most=f"{r.randint(1, 9)}.{r.choice([25, 5, 75])}"),
    ]
    m.add(*r.sample(pieces, r.randint(1, 4)))
    v = r.randint(100, 99999)
    want, rest = k, v
    while rest:
        want = (want * base + rest % 10) % mod
        rest //= 10
    m.test(f"{n}_check", f"t.equal({n}_check({v}), want: {want})", f"t.equal({n}_check(0), want: {k})")
    m.export("int", fn=f"{n}_check")


def part_sequences(m):
    """Lazy sequences: endless ones, limits and chains."""
    r = m.rng
    N, n = m.noun()
    a, b, c = r.randint(1, 9), r.randint(2, 4), r.randint(0, 9)
    m.add(fill("""
/// The $n numbers, without end.
fn ${n}_series(start: Int) -> Seq<Int> {
  Seq.unfold(start, fn(n) { Some((n, n * $b + $c)) })
}""", n=n, b=b, c=c))
    cond, keep = r.choice([("x % 2 == 0", lambda x: x % 2 == 0), ("x % 3 != 0", lambda x: x % 3 != 0),
                           (f"x > {a * 3}", lambda x: x > a * 3)])
    length = r.randint(4, 9)
    links = [f"    .filter(fn(x) {{ {cond} }})"]
    add = r.randint(1, 20)
    mapped = r.random() < 0.5
    if mapped:
        links.append(f"    .map(fn(x) {{ x + {add} }})")
    m.add(f"/// The sum of the picked numbers of the series from `start`.\npub fn {n}_sum(start: Int) -> Int {{\n"
          f"  let picked = {n}_series(start).limit({length})\n" + "\n".join(links)
          + "\n  return picked.fold(0, fn(sum, x) { sum + x })\n}")
    if r.random() < 0.6:
        m.add(fill("""
fn ${n}_values(texts: List<String>) -> List<Int> {
  let parsed = texts.seq()
    .filter_map(fn(text) { Int.parse(text.trim()) })
    .filter(fn(value) { value >= $low })
  return parsed.to_list()
}""", n=n, low=r.randint(0, 9)))
        m.test(f"{n}_values", f't.equal({n}_values(["12", "x", " 30 "]), want: [12, 30])')
    if r.random() < 0.6:
        size = r.randint(2, 6)
        m.add(fill("""
/// `items` in pages of $size, the last one shorter.
fn ${n}_pages<T>(items: List<T>) -> List<List<T>> {
  var pages: List<List<T>> = []
  var page: List<T> = []
  for item in items {
    page.push(item)
    if page.len() == $size {
      pages.push(page)
      page = []
    }
  }
  if !page.is_empty() {
    pages.push(page)
  }
  return pages
}""", n=n, size=size))
        m.test(f"{n}_pages", f"let pages = {n}_pages(Seq.range(from: 0, to: {size + 1}).to_list())",
               "t.equal(pages.len(), want: 2)", f"t.equal(pages.last(), want: Some([{size}]))")
    x, xs = a, []
    for _ in range(length):
        xs.append(x)
        x = x * b + c
    want = sum(x + (add if mapped else 0) for x in xs if keep(x))
    m.test(f"{n}_sum", f"t.equal({n}_sum({a}), want: {want})")
    m.export("int", fn=f"{n}_sum")


def part_backlog(m):
    """Work taken from a library heap or deque in turn."""
    r = m.rng
    N, n = m.noun()
    m.use("std.collections")
    jobs = [r.randint(1, 40) for _ in range(r.randint(3, 7))]
    budget = r.randint(20, 90)
    if r.random() < 0.5:
        m.add(fill("""
/// The jobs a $n finishes in `budget`, the shortest first.
fn finish_$n(jobs: List<Int>; budget: Int) -> List<Int> {
  var waiting = collections.Heap.from(jobs)
  var left = budget
  var done: List<Int> = []
  while let Some(job) = waiting.pop() {
    if job > left {
      break
    }
    left = left - job
    done.push(job)
  }
  return done
}""", n=n))
        done, left = 0, budget
        for j in sorted(jobs):
            if j > left:
                break
            left -= j
            done += 1
    else:
        turn = r.randint(5, 15)
        m.add(fill("""
/// The jobs a $n finishes in `budget`, when each gets $turn at a time.
fn finish_$n(jobs: List<Int>; budget: Int) -> List<Int> {
  var waiting = collections.Deque.from(jobs)
  var left = budget
  var done: List<Int> = []
  while let Some(job) = waiting.pop_front() {
    let spent = job.min($turn)
    if spent > left {
      return done
    }
    left = left - spent
    if job > spent {
      waiting.push_back(job - spent)
    } else {
      done.push(spent)
    }
  }
  return done
}""", n=n, turn=turn))
        done, left, queue = 0, budget, list(jobs)
        while queue:
            j = queue.pop(0)
            spent = min(j, turn)
            if spent > left:
                break
            left -= spent
            if j > spent:
                queue.append(j - spent)
            else:
                done += 1
    if r.random() < 0.6:
        m.add(fill("""
fn ${n}_ledger(entries: List<(Int, String)>) -> List<String> {
  var days: collections.SortedMap<Int, String> = collections.SortedMap.empty()
  for (day, note) in entries {
    match days.get(day) {
      Some(kept) => days.insert(day, f"{kept}, {note}"),
      None => days.insert(day, note),
    }
  }
  return days.keys()
    .map(fn(day) { f"day {day}" })
}""", n=n))
    m.add(f"/// How many of today's jobs fit in `budget`.\npub fn {n}_finished(budget: Int) -> Int {{\n"
          f"  finish_{n}({jobs}, budget: budget).len()\n}}")
    m.test(f"{n}_budget", f"t.equal({n}_finished({budget}), want: {done})", f"t.equal({n}_finished(0), want: 0)")
    m.export("int", fn=f"{n}_finished")


PARTS = [part_record, part_state, part_generic, part_interface, part_parser, part_grouping,
         part_wording, part_pricing, part_events, part_rules, part_ordering, part_tree,
         part_effects, part_table, part_numbers, part_sequences, part_backlog]

# -------------------------------------------------------------- core modules

CORE = {
    "cash": """
/// An amount in cents.
pub type Money = { cents: Int }

pub let nothing: Money = Money(0)

pub fn of_cents(cents: Int) -> Money {
  Money(cents)
}

pub fn Money.plus(self, other: Money) -> Money {
  Money(self.cents + other.cents)
}

pub fn Money.times(self, count: Int) -> Money {
  Money(self.cents * count)
}

pub fn Money.show(self) -> String {
  let whole = self.cents.abs() / 100
  let rest = self.cents.abs() % 100
  let sign = if self.cents < 0 { "-" } else { "" }
  let zero = if rest < 10 { "0" } else { "" }
  return f"{sign}{whole}.{zero}{rest}"
}

impl Show for Money

pub fn sum(amounts: List<Money>) -> Money {
  amounts.fold(nothing, fn(all, amount) { all.plus(amount) })
}
""",
    "wording": """
import std.string

/// `text` with spaces in front until it is `width` long.
pub fn pad_left(text: String; width: Int) -> String {
  var out = text
  while out.len() < width {
    out = f" {out}"
  }
  return out
}

pub fn slug(text: String) -> String {
  text.trim().lower().replace(from: " ", to: "-")
}

/// `a, b and c`.
pub fn listed(names: List<String>) -> String {
  let count = names.len()
  if count < 2 {
    return names.first().or("nobody")
  }
  let head = string.join(names.slice(from: 0, to: count - 1), separator: ", ")
  let tail = names.last().or("")
  return f"{head} and {tail}"
}
""",
    "ids": """
/// A number that names one thing.
pub type Id = new Int

pub fn checked(number: Int) -> Option<Id> {
  if number > 0 {
    Some(Id(number))
  } else {
    None
  }
}

pub fn Id.next(self) -> Id {
  Id(self.value + 1)
}

pub fn Id.show(self) -> String { f"#{self.value}" }

impl Show for Id
""",
    "bounds": """
pub type Percent = Int in 0..=100

pub fn clamp(value: Int; low: Int, high: Int) -> Int {
  if value < low {
    low
  } else if value > high {
    high
  } else {
    value
  }
}

/// `percent` of `sum`, rounded down.
pub fn share(sum: Int; percent: Percent) -> Int {
  sum * percent / 100
}
""",
    "audit": """
import app.core.ids

/// One line of the audit log.
pub type Entry = { subject: String, count: Int, about: Option<ids.Id> }

pub fn note(subject: String; count: Int) -> Entry {
  Entry(subject: subject, count: count, about: None)
}

pub fn Entry.on(self, id: ids.Id) -> Entry {
  Entry(about: Some(id), ..self)
}

pub fn Entry.line(self) -> String {
  match self.about {
    Some(id) => f"{self.subject} {id}: {self.count}",
    None => f"{self.subject}: {self.count}",
  }
}
""",
    "faults": """
/// What can go wrong in any package.
pub type Fault =
  | Missing(what: String)
  | Invalid(what: String)
  | Exhausted(limit: Int)

pub fn Fault.explain(self) -> String {
  match self {
    Missing(what) => f"{what} is missing",
    Invalid(what) => f"{what} is not valid",
    Exhausted(limit) => f"more than {limit}",
  }
}

pub fn require(text: String; what: String) -> Result<String, Fault> {
  if text.trim().is_empty() {
    return Err(Missing(what))
  }
  return Ok(text.trim())
}
""",
}


def core_calls(m, name):
    """A function that uses core module `name`."""
    r = m.rng
    N, n = m.noun()
    k = r.randint(2, 60)
    m.use(f"app.core.{name}")
    if name == "cash":
        m.add(r.choice([fill("""
fn ${n}_bill(counts: List<Int>) -> cash.Money {
  let each = cash.of_cents($k)
  return cash.sum(counts.map(fn(count) { each.times(count) }))
}""", n=n, k=k * 5), fill("""
fn ${n}_owed(paid: cash.Money; due: cash.Money) -> String {
  let left = due.cents - paid.cents
  if left <= 0 {
    return "settled"
  }
  return f"{cash.of_cents(left)} of {due} left"
}""", n=n)]))
    elif name == "wording":
        m.add(r.choice([fill("""
fn ${n}_column(names: List<String>) -> List<String> {
  let widest = names.fold(0, fn(most, name) { most.max(name.len()) })
  return names.map(fn(name) { wording.pad_left(name, width: widest + $k) })
}""", n=n, k=k % 4 + 1), fill("""
fn ${n}_path(owner: String; names: List<String>) -> String {
  let people = wording.listed(names)
  return f"{wording.slug(owner)}/{wording.slug(people)}"
}""", n=n)]))
    elif name == "ids":
        m.add(r.choice([fill("""
fn ${n}_after(number: Int) -> String {
  match ids.checked(number) {
    Some(id) => f"$n {id.next()}",
    None => "$n without a number",
  }
}""", n=n), fill("""
fn ${n}_numbers(numbers: List<Int>) -> List<ids.Id> {
  var found: List<ids.Id> = []
  for number in numbers {
    guard let Some(id) = ids.checked(number - $k) else {
      continue
    }
    found.push(id)
  }
  return found
}""", n=n, k=k)]))
    elif name == "bounds":
        m.add(r.choice([fill("""
fn ${n}_fee(sum: Int; asked: Int) -> Int {
  let percent = bounds.Percent.of(asked).or($k)
  return bounds.share(sum, percent: percent)
}""", n=n, k=k), fill("""
fn ${n}_level(value: Int) -> Int {
  bounds.clamp(value * $k, low: $low, high: $high)
}""", n=n, k=k, low=r.randint(0, 20), high=r.randint(100, 900))]))
    elif name == "audit":
        m.add(r.choice([fill("""
fn ${n}_note(count: Int) -> String {
  audit.note("$n", count: count + $k).line()
}""", n=n, k=k), fill("""
fn ${n}_trail(names: List<String>) -> List<audit.Entry> {
  names.map(fn(name) { audit.note(name, count: name.len() * $k) })
}""", n=n, k=k)]))
    else:
        m.add(r.choice([fill("""
fn ${n}_owner(text: String) -> Result<String, faults.Fault> {
  let name = faults.require(text, what: "$n owner")?
  if name.len() > $k {
    return Err(faults.Exhausted($k))
  }
  return Ok(name.upper())
}""", n=n, k=k + 8), fill("""
fn ${n}_problem(text: String) -> String {
  match faults.require(text, what: "$n") {
    Ok(name) => name,
    Err(faults.Missing(what)) => f"give a {what}",
    Err(fault) => fault.explain(),
  }
}""", n=n)]))


def calls(m, other):
    """A function that uses one or two things module `other` exports; returns
    an Int expression over it for the module's plan."""
    r = m.rng
    q = other.leaf
    m.use(other.path)
    out = []
    for kind, x in r.sample(other.exports, min(len(other.exports), r.randint(1, 2))):
        N, n = m.noun()
        k = r.randint(2, 60)
        if kind == "record":
            T = x["type"]
            m.add(fill("""
/// The load of `count` new entries, numbered from $k.
fn ${n}_load(count: Int) -> Int {
  var entries: List<$q.$T> = []
  for i in 0..<count {
    entries.push($q.$T.starting(i + $k))
  }
  return entries.fold(0, fn(sum, entry) { sum + entry.load() })
}""", n=n, q=q, T=T, k=k) if r.random() < 0.5 else fill("""
type ${N}Link = { entry: $q.$T, copies: Int }

fn ${N}Link.load(self) -> Int {
  self.entry.load() * self.copies
}

fn ${n}_load(id: Int) -> Int {
  let link = ${N}Link(entry: $q.$T.starting(id), copies: $k)
  return link.load()
}""", N=N, n=n, q=q, T=T, k=k))
            out.append(f"{n}_load(count)")
        elif kind == "state":
            a, b = x["plain"]
            arms = [f"    {q}.{a} => {k},", f"    {q}.{b} => {k + 1},"]
            arms += [f"    {q}.{v}(_) => {k + 2 + i}," for i, v in enumerate(x["one"][: r.randint(0, 2)])]
            if len(arms) < x["count"]:
                arms.append("    other => other.label().len(),")
            m.add(f"/// The points for the state stored under `code`.\nfn {n}_points(code: Int) -> Int {{\n"
                  f"  match {q}.{x['make']}(code) {{\n    Some(state) => {n}_worth(state),\n"
                  "    None => 0,\n  }\n}",
                  f"fn {n}_worth(state: {q}.{x['type']}) -> Int {{\n  match state {{\n"
                  + "\n".join(arms) + "\n  }\n}")
            out.append(f"{n}_points(count)")
        elif kind == "result":
            worded = r.random() < 0.5
            m.add(fill("""
/// The first of `texts` that reads, or why the last did not.
fn first_$n(texts: List<String>) -> Result<Int, String> {
  var problem = "nothing to read"
  for text in texts {
    match $q.$f(text) {
      Ok(value) => {
        return Ok(value)
      },
      Err(e) => {
        problem = e.explain()
      },
    }
  }
  return Err(problem)
}""", n=n, q=q, f=x["fn"]) if worded else fill("""
fn first_$n(texts: List<String>) -> Result<Int, $q.$E> {
  var sum = $k
  for text in texts {
    sum = sum + $q.$f(text)?
  }
  return Ok(sum)
}""", n=n, q=q, f=x["fn"], E=x["error"], k=k))
            m.add(fill("""
fn ${n}_or_zero(count: Int) -> Int {
  match first_$n([f"{count}", "$k"]) {
    Ok(value) => value,
    $failed,
  }
}""", n=n, k=k, failed="Err(_) => 0" if worded else "Err(e) => -e.explain().len()"))
            out.append(f"{n}_or_zero(count)")
        elif kind == "int":
            m.add(r.choice([fill("""
fn ${n}_estimate(count: Int) -> Int {
  let base = $q.$f(count)
  if base > $k {
    return base - $k
  }
  return base
}""", n=n, q=q, f=x["fn"], k=k), fill("""
fn ${n}_estimate(count: Int) -> Int {
  let samples = [count, count + 1, count + $k]
  let found = samples.map(fn(sample) { $q.$f(sample) })
  return found.fold(0, fn(most, x) { most.max(x) })
}""", n=n, q=q, f=x["fn"], k=k), fill("""
fn ${n}_estimate(count: Int) -> Int {
  var sum = 0
  for i in 0..<count.min($k) {
    sum = sum + $q.$f(i)
  }
  return sum
}""", n=n, q=q, f=x["fn"], k=k)]))
            out.append(f"{n}_estimate(count)")
        elif kind == "measure":
            names = r.sample(CITIES, r.randint(2, 5))
            m.add(f"fn {n}_measure(factor: Int) -> Int {{\n  let names = [{quoted(names)}]\n"
                  f"  return names.fold(0, fn(sum, name) {{\n    let each = {q}.{x['fn']}(name)\n"
                  "    return sum + each * factor\n  })\n}")
            out.append(f"{n}_measure(count)")
        else:
            m.add(fill("""
fn ${n}_titles(names: List<String>) -> List<String> {
  var titles: List<String> = []
  for (i, name) in names.enumerate() {
    let title = $q.$f(name)
    if titles.contains(title) {
      titles.push(f"{title} ({i + $k})")
    } else {
      titles.push(title)
    }
  }
  return titles
}""", n=n, q=q, f=x["fn"], k=k))
            out.append(f'{n}_titles(["{r.choice(CITIES)}", "{r.choice(CITIES)}"]).len() + count')
    return out


# Marks the literal an edited round replaces.
MARK = "\x01"


def plan(m, terms):
    """The function that adds up what the module gets from its imports. It
    holds the edit point: a plain literal in an ordinary body."""
    r = m.rng
    names = ["first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth", "ninth"]
    lines = [f"  let {a} = {t}" for a, t in zip(names, terms)]
    used = names[: len(lines)]
    body = "\n".join(lines) + ("\n" if lines else "")
    total = " + ".join([*used, f"count * {MARK}{r.randint(1000, 9999)}{MARK}"])
    limit = r.randint(10000, 99999)
    leaf = m.leaf
    m.add(f"/// The load of the {leaf.replace('_', ' ')} for `count` entries.\n"
          f"pub fn plan_{leaf}(count: Int) -> Int {{\n{body}  let total = {total}\n"
          f"  if total > {limit} {{\n    return {limit}\n  }}\n  return total\n}}")


# ------------------------------------------------------------------- program


class Program:
    """The files of one program, and where an edited round may edit."""

    def __init__(self):
        self.files = {}
        self.edits = []
        self.stats = {"modules": 0, "features": 0, "imports": 0}
        self.module_lines = []

    def put(self, path, text):
        """Adds a file, noting its edit point; returns its line count."""
        if MARK in text:
            before, literal, after = text.split(MARK)
            self.edits.append((path, before, after))
            text = before + literal + after
        long = [l for l in text.splitlines() if len(l) > WIDTH and not l.lstrip().startswith("//")]
        if long:
            raise Failed(f"{path}: a line past {WIDTH} columns: {long[0].strip()}")
        self.files[path] = text
        return text.count("\n")

    def put_module(self, m):
        d = "src/" + m.path.removeprefix("app.").replace(".", "/")
        lines = self.put(f"{d}/{m.leaf}.agl", m.files[0].text(m.path))
        for f in m.files[1:]:
            lines += self.put(f"{d}/more.agl", f.text(m.path))
        if m.tests.items:
            lines += self.put(f"{d}/{m.leaf}_test.agl", m.tests.text(m.path))
        return lines

    def lines(self):
        return sum(t.count("\n") for t in self.files.values())

    def write(self, root):
        for path, text in [("agl.toml", MANIFEST), *self.files.items()]:
            at = root / path
            at.parent.mkdir(parents=True, exist_ok=True)
            at.write_text(text)


@functools.lru_cache(maxsize=2)
def deal(block):
    """The part lists of one block of modules: every template equally often,
    none twice in a module."""
    rng = random.Random(f"{SEED}:block:{block}")
    counts = rng.sample(PART_COUNTS, len(PART_COUNTS))
    total = sum(counts)
    # What is left of each template; the odd ones rotate from block to block.
    left = [total // len(PARTS) + ((i + block * 7) % len(PARTS) < total % len(PARTS)) for i in range(len(PARTS))]
    hands = [None] * len(counts)
    for i in sorted(range(len(counts)), key=lambda i: -counts[i]):
        # The fullest piles first keeps enough different ones for the rest.
        order = sorted(range(len(PARTS)), key=lambda p: (-left[p], rng.random()))[: counts[i]]
        for p in order:
            left[p] -= 1
        hands[i] = [PARTS[p] for p in rng.sample(order, len(order))]
    return hands


def make_module(i, feature, siblings, base):
    """Module i. `siblings` are the earlier modules of its feature; `base`
    the first two modules of every earlier feature, which import only core."""
    m = Module(f"app.{feature}.{leaf_name(i)}", i)
    r = m.rng
    parts = deal(i // len(PART_COUNTS))[i % len(PART_COUNTS)]
    for n, part in enumerate(parts):
        if n == PARTS_PER_FILE:
            m.files.append(File())
            m.at = 1
        part(m)
    m.at = 0
    for core in r.sample(sorted(CORE), r.randint(1, 3)):
        core_calls(m, core)
    j = len(siblings)
    # Three layers, so the longest chain of imports is the same at every size.
    lower = siblings[: 0 if j < 2 else 2 if j < 5 else 5]
    others = r.sample(lower, min(len(lower), r.randint(1, 3)))
    if j >= 2 and base and r.random() < 0.7:
        others.append(r.choice(base))
    terms = [t for other in others for t in calls(m, other)]
    plan(m, terms)
    if r.random() < 0.25:
        m.tests = File()
    return m


def main_file(first):
    f = File()
    f.imports = {m.path for m in first}
    rows = "\n".join(f'    ("{m.leaf}", {m.leaf}.plan_{m.leaf}(count)),' for m in first)
    f.items = [f"fn report(count: Int) -> List<(String, Int)> {{\n  [\n{rows}\n  ]\n}}", """
pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  for (name, load) in report(args.len()) {
    io.console.print(f"{name}: {load}")?
  }
  return Ok(())
}""".strip()]
    return f.text("app")


def generate(target):
    """A program of about `target` lines: the module boundary nearest to it."""
    p = Program()
    lines = 0
    for name, text in CORE.items():
        lines += p.put(f"src/core/{name}/{name}.agl", f"module app.core.{name}\n\n{text.strip()}\n")
    first, base, siblings, i = [], [], [], 0
    while True:
        if i % MODULES_PER_FEATURE == 0:
            base += siblings[:2]
            siblings = []
            feature = feature_name(i // MODULES_PER_FEATURE)
        m = make_module(i, feature, siblings, base)
        one = Program()
        size = one.put_module(m)
        # Module 0 is always there, and main.agl adds about 20 lines.
        if i and lines + size - target > target - lines:
            break
        if len(first) < 4:
            first.append(m)
            lines += (p.put("src/main.agl", main_file(first)) if len(first) == 4 else 0)
        p.put_module(m)
        lines += size
        siblings.append(m)
        p.module_lines.append(size)
        p.stats["modules"] += 1
        p.stats["features"] = i // MODULES_PER_FEATURE + 1
        p.stats["imports"] += len({x for f in m.files for x in f.imports if x.startswith("app.")})
        i += 1
    if "src/main.agl" not in p.files:
        p.put("src/main.agl", main_file(first))
    return p


# -------------------------------------------------------------------- timing


def check(agl, root, cache):
    """One `agl check` of the package at `root`: its metrics. Anything but
    exit 0 and silence fails the run."""
    env = {**os.environ, "AGL_CACHE_DIR": str(cache)}
    with tempfile.TemporaryFile() as out:
        t = time.perf_counter()
        p = subprocess.Popen([str(agl), "check"], cwd=root, env=env, stdout=out, stderr=out)
        # wait4 gives this child's own usage, not the sum over all children.
        _, status, use = os.wait4(p.pid, 0)
        wall = time.perf_counter() - t
        p.returncode = os.waitstatus_to_exitcode(status)
        out.seek(0)
        said = out.read().decode(errors="replace").strip()
    if p.returncode != 0 or said:
        raise Failed(f"agl check in {root}: status {p.returncode}: {said[:600] or 'no output'}")
    # ru_maxrss is in bytes on macOS and KiB on Linux.
    rss = use.ru_maxrss * (1 if sys.platform == "darwin" else 1024) / (1 << 20)
    return {"wall_s": wall, "cpu_s": use.ru_utime + use.ru_stime, "rss_mib": rss}


def cold(agl, root, work):
    """A check with a cache directory of its own, empty and then removed."""
    cache = Path(tempfile.mkdtemp(prefix="cold-", dir=work))
    try:
        return check(agl, root, cache)
    finally:
        shutil.rmtree(cache, ignore_errors=True)


def cache_file(cache):
    """The one file `agl` keeps for a package: (path, what a write changes)."""
    found = sorted(cache.glob("check-*"))
    if len(found) != 1:
        raise Failed(f"expected one cache file in {cache}, found {len(found)}")
    s = found[0].stat()
    return found[0], (s.st_ino, s.st_mtime_ns, s.st_size)


class Subject:
    """One program on disk, its cache and its rounds."""

    def __init__(self, size, program, root, work):
        self.size, self.program, self.root = size, program, root
        self.cache = work / f"cache-{size}"
        self.cache.mkdir()
        self.rounds = {"cold": [], "edited": []}
        source = sum(len(t.encode()) for t in program.files.values())
        self.kept = source >= CACHED_FROM
        self.bytes = source

    def prime(self, agl):
        """Fills the cache, and proves that a check accepts all of it: one
        without an edit finds nothing to add and leaves the file alone."""
        check(agl, self.root, self.cache)
        if self.kept:
            _, before = cache_file(self.cache)
            self.unedited = check(agl, self.root, self.cache)
            if cache_file(self.cache)[1] != before:
                raise Failed(f"{self.size} lines: a check without an edit rewrote the cache")

    def edited(self, agl, turn, point):
        """A check after the edit of round `turn` at edit point `point`."""
        path, before, after = self.program.edits[point]
        (self.root / path).write_text(f"{before}{10000 + turn}{after}")
        _, old = cache_file(self.cache)
        got = check(agl, self.root, self.cache)
        if cache_file(self.cache)[1] == old:
            raise Failed(f"{self.size} lines: the check after an edit of {path} left the cache as it was")
        return got

    def result(self):
        p, s = self.program, self.program.stats
        lines = p.lines()
        out = {"target": self.size, "lines": lines, "files": len(p.files), "bytes": self.bytes,
               "modules": s["modules"], "features": s["features"], "core_modules": len(CORE),
               "imports_per_module": s["imports"] / s["modules"],
               "module_lines": {"min": min(p.module_lines), "median": statistics.median(p.module_lines),
                                "max": max(p.module_lines)}}
        for kind, rounds in self.rounds.items():
            if rounds:
                out[kind] = median_of(rounds)
                out[kind]["us_per_line"] = out[kind]["wall_s"] / lines * 1e6
        if self.kept:
            out["unedited"] = self.unedited
        return out


def median_of(rounds):
    """The median of each metric and, under `rounds`, its value in every round."""
    vals = {k: [r[k] for r in rounds] for k in rounds[0]}
    return {**{k: statistics.median(v) for k, v in vals.items()}, "rounds": vals}


def version(cmd):
    p = subprocess.run(cmd, capture_output=True, text=True)
    return (p.stdout or p.stderr).strip()


def ratios(results, startup):
    """Time per line of the largest program over that of the smallest; with
    `_less_startup`, after the fixed cost is taken off both."""
    if len(results) < 2:
        return {}
    small, large = results[0], results[-1]
    out = {}
    for k in ("cold", "edited"):
        if k in small and k in large:
            a, b = small[k]["wall_s"], large[k]["wall_s"]
            lines = large["lines"] / small["lines"]
            out[k] = b / a / lines
            out[f"{k}_less_startup"] = (b - startup["wall_s"]) / (a - startup["wall_s"]) / lines
    return out


def spread(r):
    """Half the range of the wall time over the rounds, as " ±3%" of its median."""
    vals = r["rounds"]["wall_s"]
    return f" ±{(max(vals) - min(vals)) / 2 / r['wall_s']:.0%}" if len(vals) > 1 else ""


def report(doc):
    """The markdown report: a row per size, the fixed cost and the ratios."""
    rows = ["| lines | files | cold | cold µs/line | edited | edited µs/line | peak memory |",
            "| ---: | ---: | ---: | ---: | ---: | ---: | ---: |"]
    for r in doc["results"]:
        cells = [f"{r['lines']:,}", f"{r['files']:,}"]
        for kind in ("cold", "edited"):
            got = r.get(kind)
            cells += [f"{got['wall_s']:.3f} s{spread(got)}", f"{got['us_per_line']:.2f}"] if got else ["-", "-"]
        rows.append("| " + " | ".join([*cells, f"{r['cold']['rss_mib']:.0f} MiB"]) + " |")
    out = ["\n".join(rows)]
    fixed = doc["startup"]["wall_s"]
    first = doc["results"][0]
    out.append(f"Fixed cost: a one-file package of {TINY.count(chr(10))} lines takes {fixed * 1000:.1f} ms, "
               f"{fixed / first['cold']['wall_s']:.0%} of the cold check of {first['lines']:,} lines. "
               "It makes small programs look slower per line, so it flatters the ratio.")
    if doc["ratios"]:
        a, b = doc["results"][0]["lines"], doc["results"][-1]["lines"]
        lines = [f"Time per line at {b:,} lines over that at {a:,}:", ""]
        for kind in [k for k in ("cold", "edited") if k in doc["ratios"]]:
            x, net = doc["ratios"][kind], doc["ratios"][f"{kind}_less_startup"]
            where = (f"within the bar of {BAR}x" if x <= BAR else f"over the bar of {BAR}x"
                     + (f", and over {STOP:.0f}x: a reason to stop" if x > STOP else ""))
            lines.append(f"- {kind}: {x:.2f}x, {where} ({net:.2f}x without the fixed cost)")
        out.append("\n".join(lines))
    return "\n\n".join(out)


def verdict(doc, sizes):
    """What --judge adds to the report, and whether the run fails."""
    notes = []
    if sizes != SIZES:
        notes.append(f"The sizes are {', '.join(f'{s:,}' for s in sizes)} lines; "
                     f"the bar is on {SIZES[0]:,} and {SIZES[1]:,}.")
    if doc["meta"]["runs"] < LEAST_ROUNDS:
        notes.append(f"Each check ran {doc['meta']['runs']} times; the bar is on the median of {LEAST_ROUNDS} rounds.")
    broken = []
    for kind in ("cold", "edited"):
        x = doc["ratios"].get(kind)
        if x is None:
            broken.append(f"no ratio for {kind}")
        elif x > BAR:
            # Three decimals, so that 1.504 does not read as 1.50 and over it.
            broken.append(f"{kind}: {x:.3f}x, over the bar of {BAR}x")
    out = ["Not a gate run:\n\n" + "\n".join(f"- {n}" for n in notes)] if notes else []
    out.append("Judged: FAILED.\n\n" + "\n".join(f"- {b}" for b in broken) if broken
               else "Judged: the line holds" + (", though this is not a gate run." if notes else "."))
    return "\n\n".join(out), bool(broken)


def sizes_of(text):
    try:
        sizes = sorted({int(s) for s in text.split(",")})
    except ValueError:
        die(f"--sizes takes whole numbers separated by commas, not {text!r}")
    if sizes[0] < 1000 or sizes[-1] > MAX_LINES:
        die(f"--sizes takes 1,000 to {MAX_LINES:,} lines")
    return sizes


def write_program(size, root):
    t = time.perf_counter()
    p = generate(size)
    p.write(root)
    print(f"wrote {p.lines():,} lines in {len(p.files):,} files, {p.stats['modules']} modules "
          f"({time.perf_counter() - t:.1f} s)", file=sys.stderr)
    return p


def measure(agl, sizes, runs, work):
    """Times every size: (results by size, the fixed cost of a tiny package)."""
    subjects = []
    for size in sizes:
        root = work / f"lines-{size}"
        s = Subject(size, write_program(size, root), root, work)
        s.prime(agl)
        subjects.append(s)
    tiny = work / "tiny"
    (tiny / "src").mkdir(parents=True)
    (tiny / "agl.toml").write_text(MANIFEST)
    (tiny / "src/main.agl").write_text(TINY)
    check(agl, tiny, work / "cache-tiny")
    # Every size edits the same modules, which are the same text in each.
    points = min(len(s.program.edits) for s in subjects)
    startup = []
    for i in range(runs):
        startup.append(cold(agl, tiny, work))
        # Turn about, so no size always follows the same neighbour.
        for s in subjects if i % 2 == 0 else reversed(subjects):
            s.rounds["cold"].append(cold(agl, s.root, work))
            if s.kept:
                s.rounds["edited"].append(s.edited(agl, i, i * 7 % points))
        print(f"round {i + 1}/{runs} done", file=sys.stderr)
    return [s.result() for s in subjects], median_of(startup)


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--agl", required=True, help="agl binary to time")
    ap.add_argument("--runs", type=int, default=5)
    ap.add_argument("--sizes", default="10000,100000", help="comma-separated line counts")
    ap.add_argument("--out", help="write the results here as JSON")
    ap.add_argument("--label", action="append", default=[], help="KEY=VALUE recorded in meta")
    ap.add_argument("--judge", action="store_true", help="exit 1 when the time per line grows past the bar")
    ap.add_argument("--keep", metavar="DIR", help="write and check the programs in DIR, and stop")
    args = ap.parse_args()

    sizes = sizes_of(args.sizes)
    if args.runs < 1:
        die("--runs takes 1 or more")
    if any("=" not in kv for kv in args.label):
        die("--label takes KEY=VALUE")
    agl = Path(args.agl).resolve()
    if not os.access(agl, os.X_OK) or agl.is_dir():
        die(f"no such program: {agl}")
    if args.out and not Path(args.out).resolve().parent.is_dir():
        die(f"no such directory: {Path(args.out).resolve().parent}")
    roots = {size: Path(args.keep).resolve() / f"lines-{size}" for size in sizes} if args.keep else {}
    for root in roots.values():
        if root.exists():
            die(f"{root} exists; remove it or name another directory")

    work = Path(tempfile.mkdtemp(prefix="agl-growth-"))
    try:
        if roots:
            for size, root in roots.items():
                write_program(size, root)
                cold(agl, root, work)
                print(root)
            return 0
        results, startup = measure(agl, sizes, args.runs, work)
    except Failed as e:
        print(f"check_growth.py: {e}", file=sys.stderr)
        return 1
    finally:
        shutil.rmtree(work, ignore_errors=True)

    meta = {
        "date": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "host": {"os": platform.system(), "arch": platform.machine(), "cpus": os.cpu_count()},
        "runs": args.runs,
        "agl": version([str(agl), "--version"]),
        "seed": SEED,
        "templates": len(PARTS),
        **dict(kv.split("=", 1) for kv in args.label),
    }
    doc = {"meta": meta, "bar": {"ratio": BAR, "stop": STOP}, "startup": startup,
           "results": results, "ratios": ratios(results, startup)}
    if args.out:
        Path(args.out).write_text(json.dumps(doc, indent=2, sort_keys=True) + "\n")
    print(report(doc))
    if not args.judge:
        return 0
    text, failed = verdict(doc, sizes)
    print("\n" + text)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
