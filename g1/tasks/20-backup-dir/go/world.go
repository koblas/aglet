package g1task

// Entry is one entry of a directory listing.
type Entry struct {
	Name  string
	IsDir bool
}

// FS is the file system. Paths are joined with "/". A path that does not
// exist gives an error satisfying errors.Is(err, fs.ErrNotExist).
type FS interface {
	// List returns the entries directly in dir, sorted by name.
	List(dir string) ([]Entry, error)
	// ReadString returns the whole content of a file.
	ReadString(path string) (string, error)
	// WriteString creates or replaces a file. Its directory must exist.
	WriteString(path string, content string) error
	// MakeDir creates a directory. Its parent must exist. When something
	// already exists at path, the error satisfies errors.Is(err, fs.ErrExist).
	MakeDir(path string) error
}
