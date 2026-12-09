# Free slots

Find the free time in a day of meetings. Every time is a whole number of minutes since midnight.
A meeting is a pair of a start and an end, with the start before the end, and it covers the
minutes from its start up to, but not including, its end. Meetings come in any order and may
overlap one another.

- `to_minutes(hour, minute)` is the time `hour:minute` in minutes since midnight:
  `to_minutes(9, 30)` is 570. It is plain arithmetic, `hour * 60 + minute`, whatever the two
  numbers are.
- `overlap(start, end, other_start, other_end)` is the number of minutes that the span from
  `start` to `end` shares with the span from `other_start` to `other_end`, and 0 when they share
  none. Two spans that only touch share none.
- `conflicts(meetings, start, end)` is the number of meetings that share at least one minute with
  the span from `start` to `end`.
- `free_slots(meetings, day_start, day_end, min_length)` lists, in ascending order, every span of
  the day from `day_start` to `day_end` that no meeting covers, is as long as it can be (it ends
  at a meeting's start or at `day_end`, and starts at a meeting's end or at `day_start`), and is
  at least `min_length` minutes long. `min_length` is at least 1. Meetings may reach outside the
  day; the slots never do.
- `busy_minutes(meetings, day_start, day_end)` is the number of minutes of the day from
  `day_start` to `day_end` that at least one meeting covers. A minute covered by two meetings
  counts once.

Example: with meetings 9:30 to 10:15, 10:00 to 11:00 and 13:00 to 14:00, and the day from 9:00
(540) to 17:00 (1020), the free slots of at least 30 minutes are `(540, 570)`, `(660, 780)` and
`(840, 1020)`, and 150 minutes are busy.

## AGL

A meeting and a slot are both a `(start, end)` tuple.

```agl
fn to_minutes(hour: Int; minute: Int) -> Int

fn overlap(start: Int; end: Int, other_start: Int, other_end: Int) -> Int

fn conflicts(meetings: List<(Int, Int)>; start: Int, end: Int) -> Int

fn free_slots(meetings: List<(Int, Int)>; day_start: Int, day_end: Int, min_length: Int)
  -> List<(Int, Int)>

fn busy_minutes(meetings: List<(Int, Int)>; day_start: Int, day_end: Int) -> Int
```

## Go

A meeting and a slot are both a `Span`. An empty result may be nil or empty.

```go
type Span struct {
	Start int
	End   int
}

func ToMinutes(hour int, minute int) int

func Overlap(start int, end int, otherStart int, otherEnd int) int

func Conflicts(meetings []Span, start int, end int) int

func FreeSlots(meetings []Span, dayStart int, dayEnd int, minLength int) []Span

func BusyMinutes(meetings []Span, dayStart int, dayEnd int) int
```
