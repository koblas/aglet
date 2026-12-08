package g1task

import (
	"fmt"
	"strings"
)

func NumberLines(console Console) (int, error) {
	printed := 0
	number := 0
	for {
		line, ok, err := console.ReadLine()
		if err != nil {
			return printed, err
		}
		if !ok {
			return printed, nil
		}
		number++
		if strings.Trim(line, " ") == "" {
			continue
		}
		if err := console.Print(fmt.Sprintf("%d: %s", number, line)); err != nil {
			return printed, err
		}
		printed++
	}
}
