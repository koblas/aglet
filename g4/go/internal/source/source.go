// Package source finds and reads the input files and writes the output files.
package source

import (
	"context"
	"errors"
	"io/fs"
	"path"
	"strings"

	"tariff/internal/calendar"
	"tariff/internal/task"
	"tariff/internal/world"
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

//profile:pure
func (e *ReadError) Error() string { return "cannot read " + e.Name }

// Unwrap returns what the operating system reported.
func (e *ReadError) Unwrap() error { return e.Err }

// WriteError is a file that cannot be written.
type WriteError struct {
	Name string
	Err  error
}

//profile:pure
func (e *WriteError) Error() string { return "cannot write " + e.Name }

// Unwrap returns what the operating system reported.
func (e *WriteError) Unwrap() error { return e.Err }

// Read returns the text of a file.
//
//profile:errors *ReadError
func Read(files fs.FS, name string) (string, error) {
	content, err := fs.ReadFile(files, name)
	if err != nil {
		return "", &ReadError{Name: name, Err: err}
	}
	return string(content), nil
}

// UsageFiles returns the names of the usage files in the byte order of their
// names. There are none when the usage directory is missing.
//
//profile:errors *ReadError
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
//
//profile:errors *ReadError, *task.PanicError, task.ErrExited, context.Canceled, context.DeadlineExceeded
func ReadEach[T any](ctx context.Context, files fs.FS, names []string, jobs int, parse func(index int, text string) T) ([]T, error) {
	results := make([]T, len(names))
	errs := make([]error, len(names))
	err := task.Run(ctx, jobs, func(_ context.Context, s *task.Scope) error {
		for i, name := range names {
			s.Go(func(context.Context) error {
				text, err := Read(files, name)
				if err != nil {
					errs[i] = err
				} else {
					results[i] = parse(i, text)
				}
				return nil
			})
		}
		return nil
	})
	if err != nil {
		return nil, err
	}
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

// WriteOutput writes files to the output directory of a period in a folder,
// making it when it is missing and replacing files that exist.
//
//profile:errors *WriteError
func WriteOutput(folder world.Folder, period calendar.Period, files []File) error {
	below := path.Join(outputDir, period.String())
	mkdirErr := folder.MakeDir(below)
	for _, f := range files {
		name := path.Join(below, f.Name)
		if mkdirErr != nil {
			return &WriteError{Name: name, Err: mkdirErr}
		}
		if err := folder.Write(name, f.Text); err != nil {
			return &WriteError{Name: name, Err: err}
		}
	}
	return nil
}
