// The Go twin of src/main.agl: one goroutine per connection, which answers
// +PONG once per RESP array (*) in each chunk it reads and flushes per chunk.
// Run as `pong PORT two`, a connection has two goroutines, as src/main.agl's
// has two tasks: one reads and passes each chunk to the other.
package main

import (
	"bufio"
	"net"
	"os"
	"strconv"
)

func answer(w *bufio.Writer, chunk []byte) error {
	for _, b := range chunk {
		if b == '*' {
			w.WriteString("+PONG\r\n")
		}
	}
	return w.Flush()
}

func session(c net.Conn) {
	defer c.Close()
	w := bufio.NewWriter(c)
	buf := make([]byte, 4096)
	for {
		n, err := c.Read(buf)
		if n > 0 && answer(w, buf[:n]) != nil {
			return
		}
		if err != nil {
			return
		}
	}
}

func readChunks(c net.Conn, chunks chan<- []byte) {
	defer close(chunks)
	buf := make([]byte, 4096)
	for {
		n, err := c.Read(buf)
		if n > 0 {
			chunks <- append([]byte(nil), buf[:n]...)
		}
		if err != nil {
			return
		}
	}
}

func sessionOfTwo(c net.Conn) {
	defer c.Close()
	w := bufio.NewWriter(c)
	chunks := make(chan []byte)
	go readChunks(c, chunks)
	for chunk := range chunks {
		if answer(w, chunk) != nil {
			// The reader's next Read fails, which closes the channel.
			c.Close()
			for range chunks {
			}
			return
		}
	}
}

func main() {
	port := 6392
	if len(os.Args) > 1 {
		if p, err := strconv.Atoi(os.Args[1]); err == nil {
			port = p
		}
	}
	serve := session
	if len(os.Args) > 2 && os.Args[2] == "two" {
		serve = sessionOfTwo
	}
	l, err := net.Listen("tcp", "127.0.0.1:"+strconv.Itoa(port))
	if err != nil {
		panic(err)
	}
	for {
		c, err := l.Accept()
		if err != nil {
			continue
		}
		go serve(c)
	}
}
