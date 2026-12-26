// The call server alone, with a line to nobody (hscalls.EchoLine), for call-check.mjs.
package main

import (
	"os"

	"github.com/rs/zerolog"
	"go.mau.fi/mautrix-whatsapp/pkg/hscalls"
)

func main() {
	if hscalls.Get(zerolog.New(os.Stderr)) == nil {
		os.Exit(1)
	}
	select {}
}
