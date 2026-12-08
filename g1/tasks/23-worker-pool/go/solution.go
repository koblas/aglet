package g1task

import (
	"strings"
	"sync"
)

// FileCount is a Counted or an Unreadable.
type FileCount interface {
	fileCount()
}

type Counted struct {
	Path  string
	Words int
}

type Unreadable struct{ Path string }

func (Counted) fileCount()    {}
func (Unreadable) fileCount() {}

type job struct {
	index int
	path  string
}

type result struct {
	index int
	count FileCount
}

func countOne(files FS, path string) FileCount {
	text, err := files.ReadString(path)
	if err != nil {
		return Unreadable{path}
	}
	words := strings.FieldsFunc(text, func(r rune) bool { return r == ' ' || r == '\n' })
	return Counted{path, len(words)}
}

func CountWords(files FS, paths []string, workers int) []FileCount {
	jobs := make(chan job)
	results := make(chan result)
	var wg sync.WaitGroup
	for w := 0; w < workers; w++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for j := range jobs {
				results <- result{j.index, countOne(files, j.path)}
			}
		}()
	}
	go func() {
		for i, p := range paths {
			jobs <- job{i, p}
		}
		close(jobs)
	}()
	go func() {
		wg.Wait()
		close(results)
	}()
	out := make([]FileCount, len(paths))
	for r := range results {
		out[r.index] = r.count
	}
	return out
}
