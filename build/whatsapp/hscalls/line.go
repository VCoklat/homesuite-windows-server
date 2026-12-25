// Package hscalls lets HomeSuite's chat page make and take WhatsApp calls over the linked device that the bridge is
// already. The page sends and receives sound over WebRTC, with the browser's own echo cancellation; this package turns
// it into what the call library takes (16 kHz, mono, 60 ms at a time) and back.
//
// Nothing here runs unless HOMESUITE_CALLS names an address to listen on, and a call that goes wrong ends that call
// alone: messages never pass through this package.
package hscalls

import (
	"context"
	"errors"

	"github.com/purpshell/meowcaller"
)

// State of a call, as the page shows it.
type State string

const (
	// Calling is one of ours that has not reached the other phone yet
	Calling State = "calling"
	// Ringing is a call that nobody has taken yet, here or there
	Ringing State = "ringing"
	// Connecting is one that was taken, and has no sound yet
	Connecting State = "connecting"
	// Active is one with sound
	Active State = "active"
	// Ended is over, for whatever reason
	Ended State = "ended"
)

// What the page says in words of its own.
var (
	ErrNotConnected = errors.New("not-connected")
	ErrNoPerson     = errors.New("no-person")
	ErrBusy         = errors.New("busy")
)

// Line is what can make calls: one WhatsApp login.
type Line interface {
	// Owner is the Matrix user whose line it is.
	Owner() string
	// Check says whether the person of a chat can be called now.
	Check(ctx context.Context, room string) error
	// Dial calls the person of a chat.
	Dial(ctx context.Context, room string) (Call, error)
}

// Call is one call with one person. Its methods may be used from anywhere.
type Call interface {
	ID() string
	// Video: the other person shows a picture too, or wants to. Only the sound is taken.
	Video() bool
	Accept(ctx context.Context) error
	Decline() error
	HangUp() error
	// Leave stops this device's ringing without a word to the caller: the phone may ring on.
	Leave() error
	Mute(ctx context.Context, on bool) error
	// Sound is asked for 60 ms after the other, and given what the other person says.
	Sound(from meowcaller.AudioSource, to meowcaller.AudioSink)
	// OnState is told of each change, in order. The reason is the library's own word.
	OnState(fn func(state State, reason string))
}
