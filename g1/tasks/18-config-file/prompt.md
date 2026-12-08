# Config file

Write `load_config`, which reads a configuration file from the file system and returns its
settings as a map from key to value.

The file is text, one setting per line. Lines are separated by `\n`; a `\n` at the very end of
the file does not start another line. Lines are numbered from 1, and every line counts, comments
and blank lines included.

- Spaces at the start and end of a line are ignored.
- A line that is then empty is blank and is skipped. A line that then starts with `#` is a
  comment and is skipped.
- Every other line is a setting, `key=value`. It is split at its first `=`. The key is the text
  before it and the value the text after it, each with spaces at the start and end removed. The
  value may be empty and may itself contain `=`.
- A setting line with no `=`, or whose key is empty, is a bad line.
- When a key appears more than once, the last value wins.

Errors, checked in this order, end the work:

- The file does not exist: `Missing`, holding the path as given.
- The file exists but cannot be read (it is a directory, for example): `Unreadable`, holding the
  path as given.
- The first bad line in the file: `BadLine`, holding its line number. Settings before it do not
  matter.

Example: the file

```
# server
host = example.com

port=8080
url = http://x/?a=b
```

gives `host` → `example.com`, `port` → `8080`, `url` → `http://x/?a=b`. Had its fourth
line been `port 8080`, the result would be `BadLine` with line 4.

The file system is handed to the function.

## AGL

```agl
type ConfigError =
  | Missing(path: String)
  | Unreadable(path: String)
  | BadLine(line: Positive)

fn load_config(files: Fs, path: String) -> Result<Map<String, String>, ConfigError | Cancelled>
```

## Go

The `FS` interface is in the given `world.go`. An empty file gives an empty, non-nil map.

```go
// ConfigError is a Missing, an Unreadable or a BadLine.
type ConfigError interface {
	error
	configError()
}

type Missing struct{ Path string }

type Unreadable struct{ Path string }

type BadLine struct{ Line int }

func (Missing) Error() string
func (Missing) configError()
func (Unreadable) Error() string
func (Unreadable) configError()
func (BadLine) Error() string
func (BadLine) configError()

func LoadConfig(files FS, path string) (map[string]string, error)
```
