package g1task

// Console is standard input and output.
type Console interface {
	// ReadLine returns the next input line without its line ending.
	// ok is false, with an empty line, once the input is over.
	ReadLine() (line string, ok bool, err error)
	// Print writes line followed by a line ending.
	Print(line string) error
}
