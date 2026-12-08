package g1task

import (
	"fmt"
	"io/fs"
	"reflect"
	"strings"
	"sync"
	"testing"
)

type hiddenFakeFS struct {
	mu    sync.Mutex
	files map[string]string
}

func (f *hiddenFakeFS) ReadString(path string) (string, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	text, ok := f.files[path]
	if !ok {
		return "", &fs.PathError{Op: "read", Path: path, Err: fs.ErrNotExist}
	}
	return text, nil
}

func hiddenCheck(t *testing.T, files map[string]string, paths []string, workers int, want []FileCount) {
	t.Helper()
	got := CountWords(&hiddenFakeFS{files: files}, paths, workers)
	if len(got) == 0 && len(want) == 0 {
		return
	}
	if !reflect.DeepEqual(got, want) {
		t.Errorf("CountWords(%q, %d) = %v, want %v", paths, workers, got, want)
	}
}

var hiddenSample = map[string]string{
	"a.txt": "one two\nthree",
	"b.txt": "  lots   of\n\nspace  \n",
	"c.txt": "",
	"d.txt": " \n \n",
}

func TestCountsEachFile(t *testing.T) {
	hiddenCheck(t, hiddenSample, []string{"a.txt", "b.txt", "c.txt", "d.txt"}, 2, []FileCount{
		Counted{"a.txt", 3}, Counted{"b.txt", 3}, Counted{"c.txt", 0}, Counted{"d.txt", 0},
	})
}

func TestUnreadableFiles(t *testing.T) {
	hiddenCheck(t, hiddenSample, []string{"x.txt", "a.txt", "y.txt"}, 3, []FileCount{
		Unreadable{"x.txt"}, Counted{"a.txt", 3}, Unreadable{"y.txt"},
	})
}

func TestRepeatedPaths(t *testing.T) {
	hiddenCheck(t, hiddenSample, []string{"a.txt", "nope.txt", "a.txt"}, 2, []FileCount{
		Counted{"a.txt", 3}, Unreadable{"nope.txt"}, Counted{"a.txt", 3},
	})
	hiddenCheck(t, hiddenSample, []string{"b.txt", "a.txt", "b.txt"}, 2, []FileCount{
		Counted{"b.txt", 3}, Counted{"a.txt", 3}, Counted{"b.txt", 3},
	})
}

func TestNoPaths(t *testing.T) {
	hiddenCheck(t, hiddenSample, nil, 4, nil)
}

func TestOneWorker(t *testing.T) {
	hiddenCheck(t, hiddenSample, []string{"c.txt", "a.txt"}, 1, []FileCount{Counted{"c.txt", 0}, Counted{"a.txt", 3}})
}

func TestMoreWorkersThanPaths(t *testing.T) {
	hiddenCheck(t, hiddenSample, []string{"b.txt", "z.txt"}, 5, []FileCount{Counted{"b.txt", 3}, Unreadable{"z.txt"}})
}

func TestManyFiles(t *testing.T) {
	files := map[string]string{}
	var paths []string
	var want []FileCount
	for i := 0; i < 12; i++ {
		p := fmt.Sprintf("f%d.txt", i)
		files[p] = strings.Repeat("w ", i)
		paths = append(paths, p)
		want = append(want, Counted{p, i})
	}
	hiddenCheck(t, files, paths, 4, want)
}
