package g1task

import (
	"errors"
	"fmt"
	"io/fs"
	"strings"
)

// ConfigError is a Missing, an Unreadable or a BadLine.
type ConfigError interface {
	error
	configError()
}

type Missing struct{ Path string }

type Unreadable struct{ Path string }

type BadLine struct{ Line int }

func (e Missing) Error() string    { return "missing: " + e.Path }
func (Missing) configError()       {}
func (e Unreadable) Error() string { return "unreadable: " + e.Path }
func (Unreadable) configError()    {}
func (e BadLine) Error() string    { return fmt.Sprintf("bad line %d", e.Line) }
func (BadLine) configError()       {}

func LoadConfig(files FS, path string) (map[string]string, error) {
	text, err := files.ReadString(path)
	if errors.Is(err, fs.ErrNotExist) {
		return nil, Missing{path}
	}
	if err != nil {
		return nil, Unreadable{path}
	}
	settings := map[string]string{}
	if text == "" {
		return settings, nil
	}
	lines := strings.Split(strings.TrimSuffix(text, "\n"), "\n")
	for i, raw := range lines {
		line := strings.Trim(raw, " ")
		if line == "" || strings.HasPrefix(line, "#") {
			continue
		}
		key, value, found := strings.Cut(line, "=")
		key = strings.Trim(key, " ")
		if !found || key == "" {
			return nil, BadLine{i + 1}
		}
		settings[key] = strings.Trim(value, " ")
	}
	return settings, nil
}
