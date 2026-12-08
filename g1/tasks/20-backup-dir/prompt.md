# Backup directory

Write `backup`, which copies every `.txt` file of one directory into a backup directory and
returns the names it copied.

1. List the directory `from`. If that fails, return the error at once: nothing is created or
   copied.
2. Make sure the directory `to` exists: create it when it is missing, even if there turns out
   to be nothing to copy. A `to` that already exists is used as it is, and the files already in
   it stay. Any other failure to create it is returned as the error.
3. Copy each entry of `from` that is a file (not a directory) and whose name ends in `.txt`
   (lower case, exactly) to `to/<name>`, with the same content. A file of that name already in
   `to` is replaced. Entries are taken in the order the listing gives them, which is by name.
   Only the entries directly in `from` are looked at: directories are not entered.
4. Return the names copied, in that order.

Any error from the file system ends the work and is returned unchanged.

Example: with `docs` holding `a.txt`, `b.md`, `c.txt`, `Z.TXT` and a directory `old.txt`,
`backup` with `from` `docs` and `to` `docs-backup` creates `docs-backup`, writes
`docs-backup/a.txt` and `docs-backup/c.txt`, and returns `["a.txt", "c.txt"]`.

Paths are joined with `/`. The file system is handed to the function.

## AGL

```agl
import std.fs

fn backup(files: Fs; from: String, to: String) -> Result<List<String>, fs.Error | Cancelled>
```

## Go

The `FS` interface is in the given `world.go`. An empty result may be nil or empty.

```go
func Backup(files FS, from string, to string) ([]string, error)
```
