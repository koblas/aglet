// The Go twin of src/main.agl: one goroutine per connection, which answers
// +PONG once per RESP array (*) in each chunk it reads and flushes per chunk.
package main

import (
	"bufio"
	"net"
	"os"
	"strconv"
)

func session(c net.Conn) {
	defer c.Close()
	w := bufio.NewWriter(c)
	buf := make([]byte, 4096)
	for {
		n, err := c.Read(buf)
		for _, b := range buf[:n] {
			if b == '*' {
				w.WriteString("+PONG\r\n")
			}
		}
		if n > 0 && w.Flush() != nil {
			return
		}
		if err != nil {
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
	l, err := net.Listen("tcp", "127.0.0.1:"+strconv.Itoa(port))
	if err != nil {
		panic(err)
	}
	for {
		c, err := l.Accept()
		if err != nil {
			continue
		}
		go session(c)
	}
}
