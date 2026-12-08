package g1task

import (
	"errors"
	"io/fs"
	"reflect"
	"testing"
)

type hiddenFakeFS struct {
	files map[string]string
	dirs  map[string]bool
}

func (f *hiddenFakeFS) ReadString(path string) (string, error) {
	if f.dirs[path] {
		return "", errors.New("is a directory")
	}
	text, ok := f.files[path]
	if !ok {
		return "", &fs.PathError{Op: "read", Path: path, Err: fs.ErrNotExist}
	}
	return text, nil
}

func hiddenLoad(t *testing.T, content string) (map[string]string, error) {
	t.Helper()
	return LoadConfig(&hiddenFakeFS{files: map[string]string{"app.conf": content}}, "app.conf")
}

func hiddenWant(t *testing.T, content string, settings map[string]string) {
	t.Helper()
	got, err := hiddenLoad(t, content)
	if err != nil {
		t.Fatalf("LoadConfig(%q) failed: %v", content, err)
	}
	if got == nil {
		t.Fatalf("LoadConfig(%q) gave a nil map", content)
	}
	if len(got) == 0 && len(settings) == 0 {
		return
	}
	if !reflect.DeepEqual(got, settings) {
		t.Errorf("LoadConfig(%q) = %v, want %v", content, got, settings)
	}
}

func hiddenWantErr(t *testing.T, got error, want error) {
	t.Helper()
	if !reflect.DeepEqual(got, want) {
		t.Errorf("error = %#v, want %#v", got, want)
	}
}

func TestReadsSettings(t *testing.T) {
	hiddenWant(t, "host = example.com\nport=8080\n", map[string]string{"host": "example.com", "port": "8080"})
}

func TestSkipsCommentsAndBlanks(t *testing.T) {
	hiddenWant(t, "# server\n\n   \n  # indented comment\nname=a\n", map[string]string{"name": "a"})
}

func TestSplitsAtTheFirstEquals(t *testing.T) {
	hiddenWant(t, "url = http://x/?a=b\nempty =\n", map[string]string{"url": "http://x/?a=b", "empty": ""})
}

func TestLastValueWins(t *testing.T) {
	hiddenWant(t, "a=1\nb=2\na=3", map[string]string{"a": "3", "b": "2"})
}

func TestEmptyFile(t *testing.T) {
	hiddenWant(t, "", map[string]string{})
	hiddenWant(t, "# nothing\n", map[string]string{})
}

func TestBadLineNumbersCountEveryLine(t *testing.T) {
	_, err := hiddenLoad(t, "# server\nhost = example.com\n\nport 8080\n")
	hiddenWantErr(t, err, BadLine{4})
}

func TestEmptyKeyIsBad(t *testing.T) {
	_, err := hiddenLoad(t, "a=1\n  = 2\n")
	hiddenWantErr(t, err, BadLine{2})
}

func TestFirstBadLineIsReported(t *testing.T) {
	_, err := hiddenLoad(t, "x\ny\n")
	hiddenWantErr(t, err, BadLine{1})
}

func TestMissingFile(t *testing.T) {
	_, err := LoadConfig(&hiddenFakeFS{}, "conf/none.conf")
	hiddenWantErr(t, err, Missing{"conf/none.conf"})
}

func TestUnreadableFile(t *testing.T) {
	_, err := LoadConfig(&hiddenFakeFS{dirs: map[string]bool{"conf": true}}, "conf")
	hiddenWantErr(t, err, Unreadable{"conf"})
}
