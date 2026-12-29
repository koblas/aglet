// Package source finds and reads the input files and writes the output files.
package source

import (
	"errors"
	"io/fs"
	"os"
	"path"
	"path/filepath"
	"strings"
	"sync"

	"tariff/internal/calendar"
)

const (
	usageDir       = "usage"
	usageExtension = ".txt"
	outputDir      = "out"
)

// ReadError is a file that cannot be read.
type ReadError struct {
	Name string
	Err  error
}

func (e *ReadError) Error() string { return "cannot read " + e.Name }

// Unwrap returns what the operating system reported.
func (e *ReadError) Unwrap() error { return e.Err }

// WriteError is a file that cannot be written.
type WriteError struct {
	Name string
	Err  error
}

func (e *WriteError) Error() string { return "cannot write " + e.Name }

// Unwrap returns what the operating system reported.
func (e *WriteError) Unwrap() error { return e.Err }

// Read returns the text of a file.
func Read(files fs.FS, name string) (string, error) {
	content, err := fs.ReadFile(files, name)
	if err != nil {
		return "", &ReadError{Name: name, Err: err}
	}
	return string(content), nil
}

// UsageFiles returns the names of the usage files in the byte order of their
// names. There are none when the usage directory is missing.
func UsageFiles(files fs.FS) ([]string, error) {
	entries, err := fs.ReadDir(files, usageDir) // sorted by name
	if errors.Is(err, fs.ErrNotExist) {
		return nil, nil
	}
	if err != nil {
		return nil, &ReadError{Name: usageDir, Err: err}
	}
	var names []string
	for _, entry := range entries {
		if strings.HasSuffix(entry.Name(), usageExtension) {
			names = append(names, path.Join(usageDir, entry.Name()))
		}
	}
	return names, nil
}

// ReadEach reads the named files, at most jobs at once, and hands each text to
// parse, which must be safe for use by several goroutines. The results are in
// the order of names. A file that cannot be read does not stop the others; the
// error is that of the first such name.
func ReadEach[T any](files fs.FS, names []string, jobs int, parse func(index int, text string) T) ([]T, error) {
	results := make([]T, len(names))
	errs := make([]error, len(names))
	indexes := make(chan int)
	var workers sync.WaitGroup
	for range min(jobs, len(names)) {
		workers.Go(func() {
			for i := range indexes {
				text, err := Read(files, names[i])
				if err != nil {
					errs[i] = err
					continue
				}
				results[i] = parse(i, text)
			}
		})
	}
	for i := range names {
		indexes <- i
	}
	close(indexes)
	workers.Wait()
	for _, err := range errs {
		if err != nil {
			return nil, err
		}
	}
	return results, nil
}

// File is an output file, named below the directory it is written to.
type File struct {
	Name string
	Text string
}

// WriteOutput writes files to the output directory of a period below dir,
// making it when it is missing and replacing files that exist.
func WriteOutput(dir string, period calendar.Period, files []File) error {
	below := path.Join(outputDir, period.String())
	target := filepath.Join(dir, filepath.FromSlash(below))
	mkdirErr := os.MkdirAll(target, 0o755)
	for _, f := range files {
		name := path.Join(below, f.Name)
		if mkdirErr != nil {
			return &WriteError{Name: name, Err: mkdirErr}
		}
		if err := os.WriteFile(filepath.Join(target, f.Name), []byte(f.Text), 0o644); err != nil {
			return &WriteError{Name: name, Err: err}
		}
	}
	return nil
}
