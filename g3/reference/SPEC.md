# tariff: a usage billing engine

`tariff` reads a price catalog, a list of accounts with their dated events, and files of metered
usage. It works out invoices, journals and reports for one month at a time. It keeps no state: every
run replays the months before the one asked for.

A version in any language is written from this file alone. All versions behave the same: the same
input gives the same bytes on standard output, the same files and the same exit status. How the code
is written is up to its author, within [Structure](#structure).

## Contents

- [Program contract](#program-contract), [Command line](#command-line), [Structure](#structure)
- Input: [Record format](#record-format), [Field types](#field-types), [catalog.txt](#catalogtxt),
  [accounts.txt](#accountstxt), [usage/](#usage), [Problems](#problems), [Loading](#loading)
- Rules: [Rounding](#rounding), [Segments](#segments), [Invoice lines](#invoice-lines),
  [Price models](#price-models), [Invoices](#invoices), [Payments](#payments), [Alerts](#alerts),
  [Filters](#filters)
- Output: [Tables](#tables), [check](#check), [bill](#bill), [invoice](#invoice),
  [explain](#explain), [compare](#compare), [find](#find), [report](#report), [history](#history),
  [remind](#remind)
- [Checks](#checks)

## Program contract

- One program, `tariff`. The language's standard library only. No network, no clock, no randomness,
  no environment variables. Dates come from the input and the arguments.
- Write it as you would write good production code in the language: idiomatic, typed, readable, with
  the names, error handling and file layout a reviewer of that language expects. Do not translate
  from another language, and do not contort the code for speed.
- Failures that input can cause are typed values with a message, not crashes. Do not use exceptions
  or panics for them, unless that is the language's normal way to signal expected errors.
- Kinds that this file lists as a closed set (commands, events, price models, coupon kinds, line
  kinds, report kinds, filter operators, kinds of cell, problems) are closed types in the code, as
  far as the language has them. They are not strings compared far from where they were read.
- Text is ASCII, so byte length and character count are the same. Every output line ends with one
  newline, and no output line ends with a space.
- The result must not depend on hash-map order, locale, thread scheduling or `--jobs`.
- Integers only. No floating point anywhere.
- It ships with its own tests, in the language's usual test tool. Every module but the entry point
  has tests of its own. They need no network, and only those of `source` and `app` may touch the
  disk. `check.py` runs the whole program against [`sample/`](#checks), so these tests need not.

## Command line

    tariff <command> <dir> [<argument> ...] [<option> ...]

| Command | Arguments after `<dir>` | Does |
| --- | --- | --- |
| `check` | none | Loads the input and counts what it holds |
| `bill` | `<period>` | Writes the period's invoices and journal, prints a summary |
| `invoice` | `<period> <account>` | Prints one invoice |
| `explain` | `<period> <account>` | Prints how each line of one invoice came about |
| `compare` | `<period> <account>` | Prints how an account's month differs from the month before |
| `find` | `<period> <filter>` | Lists the invoices that a filter picks |
| `report` | `<period> <kind>` | Prints a report: `revenue`, `usage`, `tax`, `aging` or `alerts` |
| `history` | `<period> <account>` | Prints an account's events, invoices and balance |
| `remind` | `<period>` | Prints a letter to each account that is late |

An argument that starts with `--` is an option and may stand anywhere. `--jobs` and `--format` take
the next argument as their value, whatever it is: in `--jobs --verbose` the value is `--verbose`. Of
an option given twice the last counts, but each is checked.

| Option | Does |
| --- | --- |
| `--jobs <n>` | How many usage files are read at once, 1 to 64, default 4 |
| `--format <f>` | How `compare`, `find`, `report` and `history` print their table: `text` (the default), `csv` or `json`. See [Tables](#tables) |
| `--verbose` | Writes progress to standard error, at least one line for each usage file, in any wording |

- `<period>` is a month, `YYYY-MM`.
- Exit status 0 on success. On any failure the status is 1 and standard error has one line
  `error: <message>`. The language may print more lines there, such as a trace.

The messages, in the order the checks run. The first that fails ends the program. Each of the first
three is a check of all the options: `--jobs 0 --quiet` gives `unknown option: --quiet`, though
`--jobs` stands first:

| Message | When |
| --- | --- |
| `unknown option: <word>` | An option other than the three above. Options are read left to right |
| `--jobs needs a whole number from 1 to 64` | Its value is missing or is not a `count` in that range |
| `--format needs text, csv or json` | Its value is missing or is none of these |
| `no command` | No arguments are left once the options are taken out |
| `unknown command: <word>` | The first argument is no command |
| `--format does not go with <command>` | The option is there, whatever its value, and the command is not one of its four |
| `<command> needs <n> arguments, got <m>` | Wrong number of arguments after the command, `<dir>` counted. Always `arguments`, also for 1 |
| `not a period: <word>` | `<period>` is not a `period` |
| `unknown report: <word>` | `<kind>` is not one of the five |
| `bad filter at <n>: <what>` | `<filter>` is not a [filter](#filters) |
| `cannot read <file>` | `catalog.txt`, `accounts.txt` or a usage file cannot be read. See [Loading](#loading) |
| `1 problem in the input`, `<n> problems in the input` | The input has [problems](#problems). They are printed on standard output first |
| `no such account: <word>` | `<account>` is not in `accounts.txt` |
| `no invoice for <account> in <period>` | `invoice` and `explain`, when there is none. `compare`, when there is none for this month and none for the one before |
| `cannot write <file>` | `bill` cannot write a file. When a directory cannot be made, `<file>` is `out/<period>/invoices.txt` |

`<file>` is always the path below `<dir>`, with `/`: `catalog.txt`, `usage/03.txt`,
`out/2026-03/journal.txt`.

## Structure

At least 20 modules, where a module is what the language calls one: a Go package, a Rust module, an
AGL module. Each job below is one module of that name, so the versions can be compared part by part.
Names may follow the language's own rules (plural, underscore). Split a module further where that
reads better. What is inside a module, its types, functions and signatures, is the author's choice.

| Module | Job |
| --- | --- |
| `money` | Amounts in cents, rates, percentages; rounding; their text |
| `calendar` | Dates and periods: parsing, text, arithmetic |
| `problem` | The problems input can have, their text and order |
| `record` | One line of input to a record kind and its fields |
| `fields` | The value types of fields, and reading them from a record |
| `catalog` | Meters, plans, charges, coupons, taxes, and reading them |
| `account` | Accounts, events and alerts, and reading them |
| `usage` | Usage records, reading them, dropping repeats |
| `source` | Finding and reading the input files, several at once; writing output files |
| `load` | The three stages of loading, and the counts |
| `timeline` | An account's events to segments |
| `rating` | Usage in a segment to a quantity and a billable quantity |
| `pricing` | A price model and a quantity to an amount and its steps |
| `discount` | Redeemed coupons to discounts |
| `tax` | The tax of an invoice |
| `invoice` | Lines, totals, credit and number of one invoice |
| `ledger` | All accounts, month by month: replay, credit balance, numbering |
| `alert` | The day an alert is reached |
| `journal` | An invoice to balanced postings |
| `aging` | Payments to open invoices, buckets and stages |
| `filter` | The text of a filter to a typed expression |
| `find` | A filter and an invoice to yes or no, and the rows of `find` |
| `compare` | Two invoices to the rows of `compare` |
| `report` | The rows of the five reports |
| `history` | The rows of `history` |
| `reminder` | Late accounts to letters |
| `table` | Kinds of cell; rows of cells to aligned text |
| `export` | Rows of cells to CSV and JSON |
| `wrap` | A paragraph to lines of a width |
| `render` | Invoices, explanations, journals and summaries to text |
| `options` | Arguments to a typed command |
| `app` | Runs a command: load, work out, print or write |

The entry point is beside these and only calls `app`.

- Only `source`, `app` and the entry point do I/O of any kind. `load` reaches the
  disk through `source` alone. Every other module is pure: it takes values and returns values.
- No import cycles. Nothing but the entry point imports `app`.
- Counted by non-blank, non-comment lines, without tests, a version is expected to be 3,000 to 5,000
  lines. Do not pad or squeeze it to get there. Say in your report what the count is.

# Input

`<dir>` holds `catalog.txt`, `accounts.txt` and a directory `usage` of files.

## Record format

A file is lines ended by a newline; the last may lack its newline. Lines are numbered from 1. A line
that is empty, holds only spaces, or whose first non-space character is `#` is skipped but counted.
Every other line is one record:

    plan id=pro name="Pro \"plus\"" fee=49.00

- First the kind, one or more of `a`–`z`. Then fields, each after one or more spaces. Spaces may
  come before the kind and at the end of the line.
- A field is a name (one or more of `a`–`z` and `_`), `=`, and a value, with no space around `=`.
- A bare value is one or more characters other than space and `"`. A quoted value stands between two
  `"`; inside, `\"` is a quote, `\\` a backslash, and any other use of `\` is malformed. A quoted
  value may be empty. After a value comes a space or the end of the line.
- Quoting is only spelling: `fee="49.00"` is `fee=49.00`. The order of the fields is free.
- Only the space character separates. A tab is a character like any other, so a line that holds
  only a tab is not skipped.

## Field types

| Type | Text | Value |
| --- | --- | --- |
| `id` | 1 to 24 of `a`–`z`, `0`–`9` and `-`, not `-` first | |
| `text` | 1 to 60 characters | |
| `region` | Two of `A`–`Z` | |
| `count` | 1 to 9 digits | A whole number. Leading zeros are allowed |
| `money` | 1 to 7 digits, `.`, 2 digits | Cents |
| `rate` | 1 to 3 digits, then optionally `.` and 1 to 6 digits | Millionths of the currency unit |
| `percent` | 1 to 3 digits, then optionally `.` and 1 or 2 digits; at most 100 | Hundredths of a percent |
| `date` | `YYYY-MM-DD`, a real day of the Gregorian calendar, 2000 to 2099 | |
| `period` | `YYYY-MM`, a real month, 2000 to 2099 | |
| `flag` | `yes` or `no` | |
| `tiers` | `<bound>:<rate>` parts joined by `,`, such as `100:0.05,1000:0.04,*:0.03` | Every bound but the last is a `count` of 1 or more, each above the one before. The last bound, and only it, is `*` |

There is one currency, and it has no name. A range beside a type narrows it: `count 1..`. The years
2000 to 2099 bound what is read. A day the program works out, such as the day an invoice of
`2099-12` is issued, may lie after them.

## catalog.txt

Fields marked with `?` are optional, with the default after them.

| Kind | Fields, in order |
| --- | --- |
| `meter` | `id` id, `name` text, `unit` id, `agg`? one of `sum`, `max`, `last` (`sum`) |
| `plan` | `id` id, `name` text, `fee` money, `trial`? count 0..365 (0), `minimum`? money (`0.00`) |
| `charge` | `plan` id, `meter` id, `model`, then the model's fields |
| `coupon` | `id` id, `kind` one of `percent`, `amount`, `value` percent or money by `kind`, `scope`? one of `all`, `fees`, `usage` (`all`), `months`? count 1..120 (no end) |
| `tax` | `region` region, `name` text, `rate` percent |

The fields of a charge by its `model`:

| Model | Fields |
| --- | --- |
| `flat` | `rate` rate, `included`? count (0) |
| `graduated` | `tiers` tiers, `included`? count (0) |
| `volume` | `tiers` tiers, `included`? count (0) |
| `package` | `size` count 1.., `price` money, `included`? count (0) |

`fee` is per seat and full month. `minimum` is the least a full month's usage costs, whatever the
seats. The key of a `charge` is its plan and its meter, written `<plan>/<meter>`. The key of a `tax`
is its region, of the others their `id`.

## accounts.txt

| Kind | Fields, in order |
| --- | --- |
| `account` | `id` id, `name` text, `region` region, `exempt`? flag (`no`), `terms`? count 0..365 (30) |
| `alert` | `id` id, `account` id, `meter` id, `above` count |

Every other kind is an **event**. Its first two fields are `account` id and `on` date:

| Event | Further fields | Means |
| --- | --- | --- |
| `subscribe` | `plan` id, `seats`? count 1..9999 (1) | The account takes a plan from that day |
| `change` | `plan`? id, `seats`? count 1..9999, at least one of them | From that day the subscription has the new plan, the new seats, or both. What is left out stays |
| `cancel` | none | The subscription ends. That day is the first not charged |
| `redeem` | `coupon` id | A coupon counts from the month of that day |
| `credit` | `amount` money, `note`? text (none) | Credit that later invoices use up |
| `extra` | `amount` money, `text` text | A charge made once, in the month of that day |
| `payment` | `amount` money | Money received |

A `change` with neither field has the problem `missing field: plan`. An account's events are taken
by date, and those of one date by their order in the file. The file need not be in date order, and
an event may come before its `account` line.

## usage/

Every entry directly in `usage` whose name ends in `.txt` is a usage file. Anything else there is
ignored. A directory with such a name is taken as a usage file that cannot be read. Files are taken in the byte order of their names. One kind of record:

| Kind | Fields, in order |
| --- | --- |
| `use` | `id` id, `account` id, `meter` id, `on` date, `qty` count |

An `id` names one measurement across all files. The same `id` again with the same four other values
is a **repeat**: it is counted and otherwise ignored, but for `no such`: when its account or meter
does not exist, the repeat has that problem as the first record has. With another value it is a
problem.

The **read order** of usage records is by file, then by line.

## Problems

A problem is a line of input and a message, printed as `<file>:<line>: <message>`. The input is
checked in three stages. A stage runs only when the stages before it found nothing. Within a stage
each line has at most one problem, the first in the order below, and all lines are checked.

**Stage 1**, each line alone:

| Message | When |
| --- | --- |
| `expected a record kind` | The line does not start with a kind followed by a space or the end of the line |
| `malformed field at column <n>` | A field breaks the record format. `<n>` counts from 1 to the first character of that field. The first such field |
| `field <name> given twice` | The first field whose name was already used on the line |
| `unknown record kind: <kind>` | A kind that does not belong in this file |
| `unknown field: <name>` | The first field, in the line's order, that the kind does not have |
| `missing field: <name>` | The first required field, in the table's order, that is not there |
| `bad <name>: "<value>"` | The first field, in the table's order, whose value is not of its type or range. `<value>` is the value with its own quotes taken off and its escapes undone, always put between two `"` |

For a `charge`, a missing or bad `model` comes before `unknown field`, since the model decides which
fields there are.

**Stage 2**, keys and references:

| Message | When |
| --- | --- |
| `duplicate <kind>: <key>` | The key of a `meter`, `plan`, `charge`, `coupon`, `tax`, `account` or `alert` was used by an earlier line of that kind |
| `usage <id> reused with other values` | See [usage/](#usage). Compared with the first record of that `id` |
| `no such <name>: <id>` | The first field named `plan`, `meter`, `coupon` or `account`, in the table's order, whose id no line defines. The definition may come later in the file |

A region with no `tax` line is not a problem.

**Stage 3**, each account's events in their order. An event with a problem is skipped and the ones
after it are still checked:

| Message | When |
| --- | --- |
| `already subscribed` | `subscribe` while a subscription runs |
| `not subscribed` | `change` or `cancel` while none runs |
| `coupon already redeemed: <id>` | The account redeemed that coupon before |

Problems are printed in the order `catalog.txt`, `accounts.txt`, usage files in their order, and by
line within a file.

## Loading

Read `catalog.txt`, then `accounts.txt`, then the usage files. A missing `usage` directory means no
usage files. A file that cannot be read ends the program with `cannot read <file>`; when several
usage files cannot be read, the message names the first in their order. When `usage` is there but
is not a directory, the message is `cannot read usage`.

Usage files are read and taken through stage 1 by workers, at most `--jobs` files at once. A file
that fails, in reading or in stage 1, does not stop the work on the others. The workers keep one set
of counts that they all add to as they go: files read, records read, and lines with a stage 1
problem. `check` prints the first two. The third must equal the number of stage 1 problems found in
usage files; a difference is a defect of the program, and it may stop on it.

# Rules

`P` is the period asked for, and `D` the number of days in the month at hand. Days are whole: a span
"from `a` to `b`" holds `a` and does not hold `b`.

## Rounding

`round(n / d)` is the nearest integer, halves up: `floor((2n + d) / 2d)`. Nothing that is rounded is
negative. Each amount is rounded once, where a rule says so.

Inputs keep every value inside a signed 64-bit integer. No quantity charged on one line passes
1,000,000,000 units. A program need not guard against more.

## Segments

An account's `subscribe`, `change` and `cancel` events cut its time into **segments**: spans of days
with one plan and one number of seats. `subscribe` starts one, `change` ends one and starts the
next, `cancel` ends one. The last may have no end. A `change` that changes nothing still starts a
new segment. A segment of no days, from two events on one date, is dropped.

The **trial** of a subscription is the first `trial` days from its `subscribe`, by the plan taken
then. A later `change` does not alter it. A new `subscribe` after a `cancel` has a trial of its own.

The **part** of a segment in a month is its days in that month. A segment with none has no part.

## Invoice lines

For each month, take the account's segments with a part in it, in date order. A part has `d` days.
Each gives these lines, in this order:

1. **Fee line.** `c` is the number of its days that are not trial days. When `c = 0` there is no fee
   line. Otherwise the amount is `round(fee * seats * c / D)`, also when that is 0.
2. **Usage lines**, one for each charge of the segment's plan, in the order of `catalog.txt`, that
   has counted usage. Usage is **counted** when it is of the account and the charge's meter, on a
   day of the part, and not on a trial day. No counted usage, no line.
   - The **quantity** by the meter's `agg`: `sum` adds up the `qty` values; `max` takes the largest;
     `last` takes the one with the latest date, and of several on that date the last in read order.
   - The **allowance** is `floor(included * d / D)`. Trial days count in `d`.
   - The **billable** quantity is the quantity less the allowance, and never below 0.
   - The amount is what the charge's model gives for the billable quantity, also when that is 0.
3. **Minimum line.** The least the part's usage costs is `m = round(minimum * c / D)`. When the
   usage lines of the part add up to less than `m`, a line makes up the difference.

After the lines of all parts come the **extra lines**, one for each `extra` event of the month, in
the order of the events. An account needs no subscription for them.

A line has a kind: `fee`, `usage`, `minimum` or `extra`. Its text:

- fee: `<plan name>, <n> seats, <c> of <D> days`. One seat is `1 seat`; it is always `days`.
- usage: `<meter name>: <quantity> <unit>, <allowance> included`
- minimum: `<plan name>: minimum usage`
- extra: its `text`

A usage record is **unrated** when no segment of its account holds its day, or that segment's plan
has no charge for its meter. It costs nothing and is only counted. A record on a trial day is not
unrated when its plan has a charge for the meter.

## Price models

`q` is the billable quantity. A rate is in millionths and an amount in cents, so a sum of
`units * rate` is divided by 10,000 as it is rounded.

| Model | Amount |
| --- | --- |
| `flat` | `round(q * rate / 10000)` |
| `graduated` | Units fill the tiers in turn. A tier takes the units above the bound before it, up to and including its own bound. Add `units * rate` over the tiers and round the sum once |
| `volume` | All of `q` at the rate of the first tier whose bound is not below `q`, rounded as `flat` |
| `package` | `ceil(q / size) * price` |

## Invoices

An account has an invoice for a month when that month gives it at least one line.

- `subtotal` is the sum of the lines.
- **Discounts.** A redeemed coupon counts in the month of its `redeem` and the months after it,
  `months` of them in all. Take the coupons that count, in the order of their events. For each, its
  base is the sum of the lines in its scope (`fees`: fee lines, `usage`: usage and minimum lines,
  `all`: every line), but no more than what the earlier discounts left of `subtotal`. A `percent`
  coupon takes `round(base * value / 10000)`, an `amount` coupon the smaller of its value and the
  base. A discount of 0 is left out.
- `taxable` is `subtotal` less the discounts.
- **Tax** is `round(taxable * rate / 10000)` by the `tax` of the account's region. An exempt
  account, and one whose region has no `tax`, pays none and shows no tax row. A tax that comes to 0
  is shown.
- `total` is `taxable` plus tax.
- **Credit.** An account's credit balance at a month is all its `credit` events dated up to the
  month's last day, less what earlier invoices used. The invoice uses the smaller of the balance and
  `total`. `due` is `total` less the credit used.
- It is issued on the first day of the next month and is payable `terms` days after that.
- Its number is `<period>/<nnnn>`: the account's place, from 1, among the accounts with an invoice
  for that month in the byte order of their ids, padded with zeros to 4 digits.

Accounts do not affect each other but for the number, so they can be worked out in any order or at
once.

## Payments

Payments are not tied to an invoice. They pay invoices oldest first, each up to its `due`. The
standing at a period is taken on the day its invoices are issued, and counts the invoices up to that
period and the payments dated up to that day, that day included. What is left when all of them are
paid is **prepaid**.

An invoice with something still open is late by the number of days from the day it is payable to the
day of the standing; 0 or less is not late. The **stage** of an account goes by its most late open
invoice:

| Days late | Bucket | | Days late | Stage |
| --- | --- | --- | --- | --- |
| 0 or less | `current` | | none, or 0 or less | `ok` |
| 1–30 | `1-30` | | 1–14 | `reminder` |
| 31–60 | `31-60` | | 15–45 | `warning` |
| 61–90 | `61-90` | | over 45 | `suspend` |
| over 90 | `over 90` | | | |

## Alerts

An alert watches the `qty` values of an account's usage records for a meter, whatever the meter's
`agg` and whether or not they are charged. Add them up from the first day of the month, by date and
then read order. The alert is **reached** on the date of the record that first takes the sum above
`above`. Each month starts from 0.

## Filters

A filter is one argument, such as `region = ON and (due > 100 or not plan = free)`. It is first cut
into tokens. Spaces separate tokens and are needed only between two words.

- A word: one or more of `a`–`z`, `A`–`Z`, `0`–`9`, `.`, `-` and `_`. The words `and`, `or` and
  `not` are keywords.
- A quoted text, written as a quoted value of a [record](#record-format).
- An operator: `=`, `!=`, `<`, `<=`, `>`, `>=`, `~`. The longest that fits is taken.
- `(` and `)`.

```
filter  = both { "or" both }
both    = single { "and" single }
single  = "not" single | "(" filter ")" | field operator value
```

A field is a word, and a value a word that is not a keyword, or a quoted text. Quoting is only
spelling here too: `due="5.00"` is `due=5.00`.

| Field | Is | Operators | Value |
| --- | --- | --- | --- |
| `account`, `name`, `region` | text of the account | `=` `!=` `~` | any |
| `plan` | the plan ids of the invoice's fee, usage and minimum lines | `=` `!=` `~` | any |
| `exempt` | flag | `=` `!=` | a `flag` |
| `lines` | the number of lines | all but `~` | a `count` |
| `subtotal`, `discount`, `tax`, `total`, `credit`, `due` | amounts, none with a `-`; `discount` is the sum | all but `~` | a `money`, or a `count` of whole units: `100` is `100.00` |

`a ~ b` is true when the text `a` contains `b`. For `plan`, `=` and `~` are true when they are for
at least one plan, and `!=` is the opposite of `=`.

A mistake is `bad filter at <n>: <what>`. `<n>` counts from 1 to the first character of the token at
fault; the end of the filter is one past its last character. Mistakes in the tokens come before all
others. The first one counts:

| What | When |
| --- | --- |
| `unexpected character` | A character that starts no token. A lone `!` is one |
| `malformed quote` | A quoted text with no end or with another use of `\`. `<n>` is its first `"` |
| `expected a field` | Something else, or the end, where a `single` must start. A keyword other than `not` and a quoted text are something else |
| `unknown field <word>` | A word there that is no field |
| `expected an operator` | Something else after a field |
| `<operator> does not go with <field>` | By the table. `<n>` is the operator |
| `expected a value` | Something else after the operator |
| `bad value "<value>"` | The value is not of the field's type. It is shown as `bad <name>` shows one |
| `expected )` | Something other than `and`, `or` and `)` after a filter in brackets |
| `expected and, or or the end` | Something else after the whole filter |

# Output

An amount is printed with two decimals and no separators, `1204.50`; one that is taken off has a `-`
in front. A percentage has two decimals, `13.00%`. A rate drops zeros at the end of its decimals,
and the point when none are left: `0.05`, `2`.

## Tables

A table has a header row and rows of cells. A column is as wide as its widest cell, header included.
Columns are separated by two spaces. Columns of amounts, counts and quantities are aligned to the
right with their headers, all others to the left. Spaces at the end of a line are left out. An empty
cell is `-`. Rows are in the byte order of their first cell, unless a rule says otherwise. A `total`
row comes last, also when there are no other rows.

With `--format csv` or `json` only the table is printed, without the line above it that `history`
has, and without the `total` row.

- `csv`: a line for the header and one for each row, cells separated by `,`. An empty cell is
  nothing. A cell that holds `,` or `"` is put between two `"`, with each `"` in it doubled.
- `json`: a line `[`, then for each row a line of two spaces and an object, `,` after all but the
  last, then a line `]`. With no rows it is the one line `[]`. An object is `{"<column>": <cell>,
  "<column>": <cell>}` in the order of the columns. Amounts, counts and quantities are numbers as
  printed in the table, an empty cell is `null`, everything else a string with `"` and `\` escaped
  by `\`.

## check

Prints `ok`, then `<name> <count>` lines, in this order: `meters`, `plans`, `charges`, `coupons`,
`taxes`, `accounts`, `alerts`, `events`, `files`, `records`, `repeats`. `files` and `records` are
the usage files and usage records read, repeats included.

## bill

Writes `out/<period>/invoices.txt` and `out/<period>/journal.txt` below `<dir>`, making the
directories that are missing and replacing files that exist. Both are written also when there are no
invoices, and are then empty. Then it prints:

    period <period>
    invoices <count>
    subtotal <amount>
    discounts <amount>
    tax <amount>
    total <amount>
    credit <amount>
    due <amount>
    unrated <count>

`unrated` counts the period's unrated records. The rest are sums over its invoices, and none has a
`-`.

`invoices.txt` holds the invoices in the order of their numbers, each as `invoice` prints it, with a
line `---` between two of them.

`journal.txt` has for each invoice, in the same order, a line `<number> <account>` and then its
postings, each `<debit or credit> <book> <amount>` after two spaces, in this order. A posting of 0
is left out:

| Side | Book | Amount |
| --- | --- | --- |
| `debit` | `receivable` | `due` |
| `debit` | `account-credit` | the credit used |
| `debit` | `discounts` | the sum of the discounts |
| `credit` | `revenue-fees` | the sum of the fee lines |
| `credit` | `revenue-usage` | the sum of the usage and minimum lines |
| `credit` | `revenue-extra` | the sum of the extra lines |
| `credit` | `tax-<region>` | the tax, with the region as written in the input |

Debits and credits of an invoice are equal. The program checks this before it writes, and a
difference is a defect of the program that stops it.

## invoice

    INVOICE 2026-03/0001
    account  acme (Acme Corp)
    period   2026-03-01 to 2026-03-31
    issued   2026-04-01
    payable  2026-05-01

    line                                  amount
    Pro, 3 seats, 31 of 31 days           147.00
    API calls: 12500 call, 1000 included   23.00

    subtotal        170.00
    coupon spring   -34.00
    tax HST 13.00%   17.68
    total           153.68
    credit          -50.00
    due             103.68

The lines are a [table](#tables) in the order of the lines. The totals below are laid out as a table
without a header, two columns, the second to the right. There is one `coupon <id>` row for each
discount. `coupon`, `tax` and `credit` rows are there only when there is such a thing; for `credit`,
when some was used. Exactly one empty line stands between the parts.

## explain

`EXPLAIN <number>`, then for each line its number and text, `<n>. <text>`, and below it its steps,
each after three spaces. A fee line has one:

    fee 49.00 x 3 x 31 / 31 = 147.00

That is `fee`, seats, `c` and `D`. A usage line has, in this order:

- one step for each counted record, by date and then read order: `<id> <date> <qty>`
- `<agg> = <quantity>`
- `included <included> x <d> / <D> = <allowance>`, only when `included` is not 0
- `billable <billable>`
- the steps of the model:

| Model | Steps |
| --- | --- |
| `flat` | `flat <q> x <rate> = <amount>` |
| `graduated` | `tier <i>: <units> x <rate>` for each tier that takes units, `<i>` from 1, then `graduated = <amount>` |
| `volume` | `volume <q> x <rate> = <amount>` |
| `package` | `package <packages> x <price> = <amount>` |

A minimum line has three steps: `minimum <minimum> x <c> / <D> = <m>`, `usage <sum of the part's
usage lines>` and `short <amount>`. An extra line has one: `extra <date> = <amount>`.

A text that ends in spaces loses them where it would end a line.

## compare

One table with the columns `line`, `before`, `after` and `change`: the account's invoice for the
month before `<period>` and the one for `<period>`. A month without an invoice counts as all 0.
Rows, in this order:

| `line` | Amount |
| --- | --- |
| `fee <plan>`, for each plan by its id | the sum of its fee lines |
| `usage <plan>/<meter>`, for each such pair by its text | the sum of its usage lines |
| `minimum <plan>`, for each plan by its id | the sum of its minimum lines |
| `extra` | the sum of the extra lines |
| `discounts` | the sum of the discounts, with `-` |
| `tax` | the tax |
| `credit` | the credit used, with `-` |
| `due` | `due` |

A row whose amounts are both 0 is left out, but for `due`. An amount of 0 has no sign. `change` is
after less before, with `+` in front when it is above 0. In `csv` and `json` the `+` is left out.
There is no `total` row.

## find

A table with a row for each invoice of the period that the filter is true for, by number. Columns:
`number`, `account`, `region`, `lines`, `subtotal`, `total`, `due`. `lines` is the number of lines.
The `total` row has `-` as `account` and `region` and adds up the rest.

## report

Each kind is one table over the period's invoices.

| Kind | A row for each | Columns |
| --- | --- | --- |
| `revenue` | plan with a line | `plan`, `accounts`, `fees`, `usage`, `extra`, `total` |
| `usage` | meter with a usage record in the period | `meter`, `records`, `quantity`, `billable`, `amount`, `unrated` |
| `tax` | region with an invoice | `region`, `name`, `rate`, `taxable`, `exempt`, `tax` |
| `aging` | account with an invoice up to the period | `account`, `current`, `1-30`, `31-60`, `61-90`, `over 90`, `prepaid`, `stage` |
| `alerts` | alert reached in the period | `alert`, `account`, `meter`, `above`, `reached`, `quantity` |

- `revenue`: `accounts` counts the accounts with a line from that plan, and in the `total` row those
  with a line of any kind. A line belongs to its segment's plan. Minimum lines are in `usage`. Extra
  lines have no plan: when there are any, they have a row whose `plan` is empty, before the others.
  Amounts are before discounts.
- `usage`: `records` and `unrated` count usage records dated in the period, repeats left out.
  `quantity`, `billable` and `amount` add up the usage lines; minimum lines are of no meter and are
  not here. The `total` row has `-` for `quantity` and `billable`, as units differ.
- `tax`: `taxable` and `exempt` add up `taxable` of the invoices of accounts that are not and that
  are exempt. A region with no `tax` has `-` as `name` and `rate`. So has the `total` row. `rate` is
  aligned to the right.
- `aging`: the open amount in each bucket, and the stage, by [Payments](#payments). The `total` row
  has `-` as `stage`.
- `alerts`: `reached` is the day, `quantity` the sum at the end of the month. No `total` row.

## history

A line `account  <id> (<name>)`, an empty line, and a table with the columns `date`, `event`,
`detail`, `amount` and `balance`. The rows are the account's invoices up to the period and its
events dated up to the day the period's invoices are issued, that day included. They go by date. On
one date invoices come first, and then events in their order. There is no `total` row.

| Event | `detail` | `amount` |
| --- | --- | --- |
| `invoice`, on the day it is issued | its number | `due` |
| `subscribe` | `<plan>, <n> seats`, and with a trial `, trial to <last trial day>`. One seat is `1 seat`, here and for `change` | empty |
| `change` | `<plan>, <n> seats`, as they are after it | empty |
| `cancel` | the plan that ends | empty |
| `redeem` | the coupon's id | empty |
| `credit` | its note, or empty | its amount |
| `extra` | its text | its amount |
| `payment` | empty | its amount with `-` in front |

`<plan>` is the plan's id. `balance` is what is owed after the row: it rises by an invoice's `due`
and falls by a payment, and nothing else moves it. Below 0 it has a `-` in front. A payment of 0 is
printed as `-0.00`; a balance of 0 as `0.00`.

## remind

A letter to each account whose [stage](#payments) at the period is not `ok`, by account id, with a
line `---` between two letters. With no letters it prints `no reminders`. A letter:

    To: birch (Birch & Sons)
    Date: 2026-05-01

    <paragraph>

    invoice       payable     days late    open
    2026-02/0002  2026-03-16         46  164.49
    2026-03/0002  2026-04-16         15  297.53
    total         -                   -  462.02

The date is the day of the standing. The table has the invoices that are late, oldest first.
`<late>` below is its total, `<n> days` the most days late, and `<name>` the account's name:

| Stage | Paragraph |
| --- | --- |
| `reminder` | `Dear <name>, <late> of your account is past the day it was payable. If you have paid in the last few days, please ignore this letter.` |
| `warning` | `Dear <name>, <late> of your account is up to <n> days late. Please pay it by <date> to keep your plan running.` The date is 14 days after the letter's |
| `suspend` | `Dear <name>, <late> of your account is up to <n> days late. Your plan will be suspended on <date> unless the full amount reaches us before that day.` The date is 7 days after the letter's |

The paragraph is wrapped at 60 characters: it is cut into words at its spaces, one or more, and a
line takes words, with one space between them, for as long as it stays within 60. A longer word has
a line of its own.

# Checks

`sample/` holds nine inputs with what each must give. A directory's `expected/` has one file for
each command, its standard output; `commands.txt` lists them as `<exit status> <expected file>
<arguments>`, with `{}` in place of `<dir>` and `_` in place of each space inside an argument. For a
failing command the `error: ` line is in a file of the same name ending in `.err`. What `bill`
writes is under `expected/out/`.

| Input | Shows |
| --- | --- |
| `sample/year` | Every record kind, event, price model and report over several months |
| `sample/empty` | A catalog with no accounts and no `usage` directory |
| `sample/lines` | Stage 1 problems |
| `sample/references` | Stage 2 problems |
| `sample/events` | Stage 3 problems |
| `sample/edges` | Rules the others do not reach: rounding once over tiers, a coupon cut to what is left, a trial with a minimum and with a change of plan, the ends of the buckets and stages, a leap year, options given twice |
| `sample/one` | One problem |
| `sample/missing` | No `accounts.txt` |
| `sample/unreadable` | Two usage files that cannot be read |

    python3 check.py <program>
    python3 check.py --jobs 16 <program>

`check.py` runs them all and names each difference. Every command gives the same with `--jobs 1` and
`--jobs 16`. The samples do not show every rule: where they are silent, this file decides.
