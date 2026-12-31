// Package world is where the program meets the operating system. It is the
// one package, beside main, that may reach for what it was not handed.
package world

import (
	"io/fs"
	"os"
	"path/filepath"
)

// Folder is a folder that a command reads its input from and writes its output
// to. Names are below the folder and have forward slashes, as in io/fs.
type Folder interface {
	// Files is for reading.
	Files() fs.FS
	// MakeDir makes a directory and those that lead to it, unless they exist.
	//
	//profile:errors *fs.PathError
	MakeDir(name string) error
	// Write writes a file, and replaces one that exists.
	//
	//profile:errors *fs.PathError
	Write(name, text string) error
}

// Folders opens folders by the path that the user gave.
type Folders interface {
	Open(path string) Folder
}

// Disk is the folders of this machine.
type Disk struct{}

// Open implements Folders. A folder that does not exist gives an error when it
// is used.
func (Disk) Open(path string) Folder { return folder(path) }

type folder string

func (f folder) Files() fs.FS { return os.DirFS(string(f)) }

func (f folder) path(name string) string {
	return filepath.Join(string(f), filepath.FromSlash(name))
}

//profile:errors *fs.PathError
func (f folder) MakeDir(name string) error {
	//nolint:gosec,wrapcheck // G301: the output is for others to read. The caller names the file.
	return os.MkdirAll(f.path(name), 0o755)
}

//profile:errors *fs.PathError
func (f folder) Write(name, text string) error {
	//nolint:gosec,wrapcheck // G306: the output is for others to read. The caller names the file.
	return os.WriteFile(f.path(name), []byte(text), 0o644)
}
