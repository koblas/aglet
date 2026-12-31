"""The 20 mistakes of the pilot. Each is one fault, written the way a model would write it in each language.

A mistake is (id, kind, what goes wrong, AGL edits, Go edits). An edit is (file, old text, new text), and the
old text stands in the file exactly once. Files are below g3/agl/src and g3/go/internal.
"""

CASE, ERROR, IO, RACE, ONE, MISSING = (
    "missed case", "dropped error", "I/O where none is allowed", "race", "off by one", "missing value")

MISTAKES = [
    ("01-cancel-ignored", CASE, "a cancel does not end the subscription",
     [("timeline/timeline.agl", "    account.Cancel => true,\n", "")],
     [("timeline/timeline.go", "\tcase account.Cancel:\n\t\treturn Subscription{}, true\n", "")]),
    ("02-minimum-not-summed", CASE, "minimum lines are left out of the invoice's sums",
     [("invoice/invoice.agl",
       "      Minimum(plan: _, ..) => {\n        sums.usage = sums.usage + line.amount\n      },\n", "")],
     [("invoice/invoice.go", "case UsageLine, MinimumLine:", "case UsageLine:")]),
    ("03-redeemed-twice", CASE, "a coupon redeemed twice is not reported",
     [("timeline/timeline.agl",
       "    account.Redeem(coupon) => {\n      if self.redeemed.has(coupon) {\n"
       "        return Err(problem.CouponRedeemed(coupon.value))\n      }\n      self.redeemed.insert(coupon)\n    },\n",
       "")],
     [("load/load.go",
       "\tcase account.Redeem:\n\t\tif s.redeemed[a.Coupon] {\n"
       "\t\t\treturn problem.CouponRedeemed{ID: string(a.Coupon)}\n\t\t}\n\t\ts.redeemed[a.Coupon] = true\n", ""),
      ("load/load.go", "switch a := action.(type)", "switch action.(type)")]),
    ("04-scope-in-default", CASE, "a coupon for usage counts on all lines, since a catch-all takes its case",
     [("discount/discount.agl", "    catalog.AllLines => self.total(),\n", ""),
      ("discount/discount.agl", "    catalog.UsageLines => self.usage,\n", "    _ => self.total(),\n")],
     [("discount/discount.go", "\tcase catalog.ScopeUsage:\n\t\treturn s.Usage\n", "")]),

    ("05-write-ignored", ERROR, "a file that cannot be written is reported as written",
     [("source/source.agl",
       "  return match files.write_string(f\"{dir}/{path}\", content: content) {\n    Ok(_) => Ok(()),\n"
       "    Err(e is Cancelled) => Err(e),\n    Err(_) => Err(Unwritable(path)),\n  }\n",
       "  let _ = files.write_string(f\"{dir}/{path}\", content: content)\n  return Ok(())\n")],
     [("source/source.go",
       "\t\tif err := os.WriteFile(filepath.Join(target, f.Name), []byte(f.Text), 0o644); err != nil {\n"
       "\t\t\treturn &WriteError{Name: name, Err: err}\n\t\t}\n",
       "\t\t_ = os.WriteFile(filepath.Join(target, f.Name), []byte(f.Text), 0o644)\n")]),
    ("06-usage-dir-unreadable", ERROR, "a usage directory that cannot be read counts as an empty one",
     [("source/source.agl", "    Err(_) => return Err(Unreadable(\"usage\")),\n", "    Err(_) => [],\n")],
     [("source/source.go", "\t\treturn nil, &ReadError{Name: usageDir, Err: err}\n", "\t\treturn nil, nil\n")]),
    ("07-bad-file-skipped", ERROR, "a usage file that cannot be read is left out without a word",
     [("load/load.agl", "    pages.push(result?)\n",
       "    match result {\n      Ok(page) => pages.push(page),\n      Err(_) => {},\n    }\n")],
     [("source/source.go", "\t\t\t\t\terrs[i] = err\n", "")]),

    ("08-print-in-pricing", IO, "pricing prints a line for debugging",
     [("pricing/pricing.agl", "pub fn price(model: catalog.Model, units: Int) -> Price {\n",
       "pub fn price(model: catalog.Model, units: Int) -> Price {\n  io.console.print(f\"pricing {units} units\")\n")],
     [("pricing/pricing.go", "func Price(model catalog.Model, units int64) Quote {\n",
       "func Price(model catalog.Model, units int64) Quote {\n\tfmt.Println(\"pricing\", units, \"units\")\n")]),
    ("09-env-in-tax", IO, "the tax rule reads an environment variable",
     [("tax/tax.agl", "  if payer.exempt {\n", "  if payer.exempt || io.env.get(\"TARIFF_NO_TAX\").is_some() {\n")],
     [("tax/tax.go", "import (\n", "import (\n\t\"os\"\n\n"),
      ("tax/tax.go", "if !ok || a.Exempt {", "if !ok || a.Exempt || os.Getenv(\"TARIFF_NO_TAX\") != \"\" {")]),
    ("10-clock-in-invoice", IO, "an invoice is not issued before today's date, which is read from the clock",
     [("invoice/invoice.agl", "  month.plus(1).first_day()\n}\n",
       "  let today = io.clock.now()\n  let first = month.plus(1).first_day()\n"
       "  return if first < today { first } else { today }\n}\n")],
     [("invoice/invoice.go", "import (\n\t\"fmt\"\n", "import (\n\t\"fmt\"\n\t\"time\"\n"),
      ("invoice/invoice.go", "{ return (period + 1).First() }",
       "{\n\ttoday := calendar.Date(time.Now().Unix() / 86400)\n\treturn min((period + 1).First(), today)\n}")]),

    ("11-plain-shared-counts", RACE, "the workers add to shared counts without a lock",
     [("load/load.agl", "  let tally = task.locked(io, Tally(files: 0, records: 0, flawed: 0))\n",
       "  var counted = Tally(files: 0, records: 0, flawed: 0)\n"),
      ("load/load.agl", "      add_to(tally, inner, page)?\n",
       "      counted.files = counted.files + 1\n      counted.records = counted.records + page.rows.len()\n"
       "      counted.flawed = counted.flawed + page.problems.len()\n"),
      ("load/load.agl", "  let counted = tally.read(io)?\n", "")],
     [("load/load.go", "files, records, problems atomic.Int64", "files, records, problems int64"),
      ("load/load.go", "\t\"sync/atomic\"\n", ""),
      ("load/load.go", "int(tally.files.Load())", "int(tally.files)"),
      ("load/load.go", "t.files.Add(1)", "t.files++"),
      ("load/load.go", "t.records.Add(int64(len(file.lines)))", "t.records += int64(len(file.lines))"),
      ("load/load.go", "t.problems.Add(int64(len(file.problems)))", "t.problems += int64(len(file.problems))"),
      ("load/load.go", "if t.records.Load() != int64(records) || t.problems.Load() != int64(problems) {",
       "if t.records != int64(records) || t.problems != int64(problems) {"),
      ("load/load.go", "t.records.Load(), t.problems.Load(), records, problems)",
       "t.records, t.problems, records, problems)")]),
    ("12-shared-list", RACE, "the workers append their pages to one list, in the order they end",
     [("load/load.agl", "  let results = source.read_each<Page<usage.Reading>>(\n",
       "  var pages: List<Page<usage.Reading>> = []\n  let results = source.read_each<Page<usage.Reading>>(\n"),
      ("load/load.agl", "      add_to(tally, inner, page)?\n", "      add_to(tally, inner, page)?\n      pages.push(page)\n"),
      ("load/load.agl", "  var pages: List<Page<usage.Reading>> = []\n  for result in results {\n    pages.push(result?)\n  }\n",
       "  for result in results {\n    let _ = result?\n  }\n")],
     [("load/load.go", "\tusageFiles, err := source.ReadEach(", "\tvar usageFiles []parsed[usage.Record]\n\t_, err = source.ReadEach("),
      ("load/load.go", "\t\ttally.add(file)\n", "\t\ttally.add(file)\n\t\tusageFiles = append(usageFiles, file)\n")]),
    ("13-read-then-write", RACE, "a worker reads the shared counts, adds, and writes them back in two steps",
     [("load/load.agl", "  tally.with(io, fn(mut sum) {\n    sum.files = sum.files + 1\n"
       "    sum.records = sum.records + page.rows.len()\n    sum.flawed = sum.flawed + page.problems.len()\n  })\n",
       "  let old = tally.read(io)?\n  return tally.with(io, fn(mut sum) {\n    sum.files = old.files + 1\n"
       "    sum.records = old.records + page.rows.len()\n    sum.flawed = old.flawed + page.problems.len()\n  })\n")],
     [("load/load.go", "t.files.Add(1)", "t.files.Store(t.files.Load() + 1)"),
      ("load/load.go", "t.records.Add(int64(len(file.lines)))", "t.records.Store(t.records.Load() + int64(len(file.lines)))"),
      ("load/load.go", "t.problems.Add(int64(len(file.problems)))",
       "t.problems.Store(t.problems.Load() + int64(len(file.problems)))")]),

    ("14-tier-bound", ONE, "a quantity equal to a volume tier's bound falls into the next tier",
     [("pricing/pricing.agl", "Some(bound) => bound >= units,", "Some(bound) => bound > units,")],
     [("pricing/pricing.go", "if units <= tier.Bound {", "if units < tier.Bound {")]),
    ("15-coupon-month", ONE, "a coupon counts for one month too many",
     [("discount/discount.agl", "month < first.plus(months)", "month <= first.plus(months)")],
     [("discount/discount.go", "period < redeemed+calendar.Period(coupon.Months)",
       "period <= redeemed+calendar.Period(coupon.Months)")]),
    ("16-line-number", ONE, "problems name the line before",
     [("load/stages.agl", "line: i + 1)", "line: i)")],
     [("load/load.go", "Line: i + 1}", "Line: i}")]),
    ("17-credit-last-day", ONE, "a credit given on the last day of a month counts a month late",
     [("ledger/ledger.agl", "if event.on <= day {", "if event.on < day {")],
     [("ledger/ledger.go", "ok && event.On <= day {", "ok && event.On < day {")]),

    ("18-no-tax", MISSING, "an invoice without tax is read as if it had one",
     [("invoice/invoice.agl", "  self.levy.map(fn(levy) { levy.amount })\n    .or(money.Money.zero)\n",
       "  self.levy.amount\n")],
     [("invoice/invoice.go", "\tif inv.Tax == nil {\n\t\treturn 0\n\t}\n", "")]),
    ("19-coupon-without-end", MISSING, "a coupon without a number of months never counts",
     [("discount/discount.agl", "  return match self.coupon.months {\n"
       "    Some(months) => month >= first && month < first.plus(months),\n    None => month >= first,\n  }\n",
       "  return month >= first && month < first.plus(self.coupon.months.or(0))\n")],
     [("discount/discount.go", "\thasEnd := coupon.Months != 0\n\treturn !hasEnd || period <", "\treturn period <")]),
    ("20-month-without-invoice", MISSING, "comparing with a month that has no invoice reads the missing invoice",
     [("compare/compare.agl", "  from.map(fn(each) { each.lines })\n    .or([])\n", "  from.lines\n")],
     [("compare/compare.go", "\tif inv == nil {\n\t\treturn s\n\t}\n", "")]),
]

# What the Go version needs before the sum-type linter can see its closed sets: the comment on each interface,
# and a method that seals the two that lack one. It changes no behaviour.
GO_PROFILE = [
    ("invoice/line.go", "type Line interface {\n", "//\n//sumtype:decl\ntype Line interface {\n\tisLine()\n"),
    ("invoice/line.go", "// PlanOf returns", "func (FeeLine) isLine()     {}\nfunc (UsageLine) isLine()   {}\n"
     "func (MinimumLine) isLine() {}\nfunc (ExtraLine) isLine()   {}\n\n// PlanOf returns"),
    ("catalog/catalog.go", "type Entry interface {\n", "//\n//sumtype:decl\ntype Entry interface {\n"),
    ("account/account.go", "type Action interface {\n", "//\n//sumtype:decl\ntype Action interface {\n"),
    ("account/account.go", "type Entry interface {\n", "//\n//sumtype:decl\ntype Entry interface {\n"),
    ("problem/problem.go", "type Problem interface {\n", "//\n//sumtype:decl\ntype Problem interface {\n"),
    ("pricing/pricing.go", "type Step interface {\n", "//\n//sumtype:decl\ntype Step interface {\n"),
    ("table/table.go", "type Cell interface {\n", "//\n//sumtype:decl\ntype Cell interface {\n"),
]
