// Command example wires everything.
package main

import (
	"fmt"
	"os"

	"dep.example/good"
	"dep.example/sneaky"

	"example/allowed"
	"example/callback"
	"example/clock"
	"example/handed"
	"example/method"
	"example/printed"
	"example/pure"
	"example/through"
)

func main() {
	text, err := allowed.Read(os.Args[1])
	if err != nil {
		fmt.Println(err)
	}
	n, _ := good.Parse(text)
	handed.Write(os.Stdout, sneaky.Format(text))
	fmt.Println(n, pure.Double(n), clock.Late(), through.Get(), printed.Show(printed.Config{}))
	callback.Run(func() { _ = os.Remove("x") })
	method.Use(method.Disk{})
}
