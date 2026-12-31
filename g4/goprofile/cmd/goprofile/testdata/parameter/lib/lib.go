// Package lib is ordinary code.
package lib

import (
	"context"
	crand "crypto/rand"
	"fmt"
	"io"
	"io/fs"
	"math/rand/v2"
	"net"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"time"
)

func bad(ctx context.Context) {
	_, _ = os.Open("x")                      // want GP201
	_, _ = net.Dial("tcp", "x:1")            // want GP201
	_ = time.Now()                           // want GP201
	_ = time.Since(time.Time{})              // want GP201
	_ = rand.IntN(6)                         // want GP201
	_, _ = crand.Read(nil)                   // want GP201
	_ = os.Getenv("HOME")                    // want GP201
	_, _ = http.DefaultClient.Get("x")       // want GP201
	_, _ = http.Get("x")                     // want GP201
	_ = exec.Command("ls")                   // want GP201
	fmt.Println("x")                         // want GP201
	fmt.Fprintln(os.Stderr, "x")             // want GP201
	println("x")                             // want GP201
	os.Exit(1)                               // want GP201
	_, _ = filepath.Glob("*")                // want GP201
	_, cancel := context.WithTimeout(ctx, 1) // want GP201
	cancel()
}

func hidden() {
	now := time.Now // want GP201
	_ = now()
	c := &http.Client{} // want GP202
	_ = c
	var d net.Dialer // want GP202
	_ = d
	_ = new(http.Client) // want GP202
}

// Good takes its authority as parameters.
func Good(files fs.FS, clock func() time.Time, r *rand.Rand, out io.Writer, c *http.Client, f *os.File) error {
	_ = clock().Add(time.Hour).Format(time.RFC3339)
	_ = r.IntN(6)
	_ = rand.New(rand.NewPCG(1, 2))
	if _, err := fs.ReadFile(files, "x"); os.IsNotExist(err) {
		return err
	}
	if _, err := c.Get("x"); err != nil {
		return fmt.Errorf("get: %w", err)
	}
	if _, err := f.Write(nil); err != nil {
		return err
	}
	_, err := fmt.Fprintln(out, filepath.Join("a", "b"))
	return err
}
