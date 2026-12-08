package g1task

import (
	"errors"
	"io/fs"
	"strings"
)

func Backup(files FS, from string, to string) ([]string, error) {
	entries, err := files.List(from)
	if err != nil {
		return nil, err
	}
	if err := files.MakeDir(to); err != nil && !errors.Is(err, fs.ErrExist) {
		return nil, err
	}
	var copied []string
	for _, e := range entries {
		if e.IsDir || !strings.HasSuffix(e.Name, ".txt") {
			continue
		}
		text, err := files.ReadString(from + "/" + e.Name)
		if err != nil {
			return nil, err
		}
		if err := files.WriteString(to+"/"+e.Name, text); err != nil {
			return nil, err
		}
		copied = append(copied, e.Name)
	}
	return copied, nil
}
