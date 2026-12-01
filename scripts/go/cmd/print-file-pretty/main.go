package main

import (
	"flag"
	"fmt"
	"os"

	"dotfiles/tools/internal/print"
)

func main() {
	nameFlag := flag.Bool("n", false, "print filename")
	flag.Parse()

	if flag.NArg() != 1 || !*nameFlag {
		fmt.Fprintf(os.Stderr, "usage: %s -n <Target>\n", os.Args[0])
		os.Exit(2)
	}

	if err := print.PrintFileName(flag.Arg(0)); err != nil {
		fmt.Fprintf(os.Stderr, "print-file-pretty: %v\n", err)
		os.Exit(1)
	}
}
