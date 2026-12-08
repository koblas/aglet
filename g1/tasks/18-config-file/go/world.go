package g1task

// FS is the file system.
type FS interface {
	// ReadString returns the whole content of the file at path. When no
	// file exists there, the error satisfies errors.Is(err, fs.ErrNotExist).
	ReadString(path string) (string, error)
}
