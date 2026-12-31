// Package method reaches the file system through an interface of its own.
package method

import "os"

// Store keeps things.
type Store interface{ Save(string) error }

// Disk is a store.
type Disk struct{}

// Save saves.
func (Disk) Save(s string) error { return os.WriteFile("out", []byte(s), 0o600) } // want GP101

// Use uses a store.
func Use(s Store) { _ = s.Save("x") }
