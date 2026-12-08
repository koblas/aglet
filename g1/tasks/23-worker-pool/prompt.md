# Worker pool

Write `count_words`, which counts the words in many files with a fixed pool of worker tasks and
returns one result per path, in the order of the paths.

- Start `workers` worker tasks (`workers` is at least 1). Hand them the jobs, one per path,
  through a channel. Each worker takes jobs from that channel until it is closed, reads the file
  through the file system, counts its words and sends the result back through a second channel.
  Collect every result there and return them in the order of `paths`, whatever order the
  workers finish in.
- A word is a maximal run of characters that are neither a space nor a newline (`\n`). A file
  that is empty or holds only spaces and newlines has 0 words.
- A file that can be read gives `Counted` with the path and its word count. A file that cannot
  be read (it does not exist, for example) gives `Unreadable` with the path; it is not an error
  of the whole call.
- A path may appear more than once; each occurrence is a job and gets its own result.
- No paths gives an empty result.

Example: with `a.txt` holding `one two\nthree` and no file `b.txt`, `count_words` on
`["a.txt", "b.txt", "a.txt"]` with 2 workers gives, in order: `Counted` with path `a.txt` and
3 words, `Unreadable` with path `b.txt`, and `Counted` with path `a.txt` and 3 words.

Tests check the results, never which worker did what.

## AGL

```agl
import std.task

type FileCount =
  | Counted(path: String, words: Natural)
  | Unreadable(path: String)

fn count_words(io: Io, paths: List<String>; workers: Positive) -> Result<List<FileCount>, task.Closed | Cancelled>
```

## Go

The file system is handed in. Its `FS` interface is in the given `world.go`, and it is safe to
use from several goroutines at once. An empty result may be nil or empty.

```go
// FileCount is a Counted or an Unreadable.
type FileCount interface {
	fileCount()
}

type Counted struct {
	Path  string
	Words int
}

type Unreadable struct{ Path string }

func (Counted) fileCount()
func (Unreadable) fileCount()

func CountWords(files FS, paths []string, workers int) []FileCount
```
