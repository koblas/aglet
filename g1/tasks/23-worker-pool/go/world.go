package g1task

// FS is the file system. It is safe for concurrent use.
type FS interface {
	// ReadString returns the whole content of the file at path.
	ReadString(path string) (string, error)
}
