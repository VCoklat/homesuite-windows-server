package connector

import (
	"testing"

	"github.com/purpshell/meowcaller"
	"go.mau.fi/whatsmeow"
	"go.mau.fi/whatsmeow/store"
)

// The call library reaches into whatsmeow for the answers to calls: a new version of it may not have them there.
func TestCallsFit(t *testing.T) {
	phone := meowcaller.NewClient(whatsmeow.NewClient(&store.Device{}, nil))
	if err := phone.VerifyCallAdapter(); err != nil {
		t.Fatal(err)
	}
}
