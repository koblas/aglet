// Package through reaches the file system by way of another package.
package through

import "example/allowed"

// Get gets it.
func Get() string { // want GP101
	s, _ := allowed.Read("settings")
	return s
}
