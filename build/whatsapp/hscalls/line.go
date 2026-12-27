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
	"time"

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
	ErrTooFew       = errors.New("too-few")
)

// Line is what can make calls: one WhatsApp login.
type Line interface {
	// Owner is the Matrix user whose line it is.
	Owner() string
	// Check says whether a chat can be called now, and whether it is a group.
	Check(ctx context.Context, room string) (group bool, err error)
	// Dial calls the person of a chat, or people of a group.
	Dial(ctx context.Context, room string, wish Wish) (Call, error)
	// People are those who can be called in a group, or, for the chat with one person, whoever can be asked to join.
	People(ctx context.Context, room string) ([]Person, error)
}

// Wish is what a new call is to be.
type Wish struct {
	Video bool
	// Who of a group, by their IDs; empty: everybody
	Who []string
}

// Person is somebody in a call, or who could be.
type Person struct {
	ID     string `json:"id"`
	Name   string `json:"name"`
	Number string `json:"number,omitempty"`
	// Here: takes part now. Otherwise the phone rings, or was not taken.
	Here  bool `json:"here,omitempty"`
	Muted bool `json:"muted,omitempty"`
	// Slot is the place of the picture on the page, from 1; 0: there is none
	Slot int `json:"slot,omitempty"`
	Turn int `json:"turn,omitempty"`
}

// Call is one call, with one person or several. Its methods may be used from anywhere.
type Call interface {
	ID() string
	// Video: it began as a video call.
	Video() bool
	Group() bool
	// Peer is the other person of a call with one.
	Peer() string
	Accept(ctx context.Context) error
	Decline() error
	HangUp() error
	// Leave stops this device's ringing without a word to the caller: the phone may ring on.
	Leave() error
	Mute(ctx context.Context, on bool) error
	// Camera: this side's picture is sent from now on, or no more.
	Camera(ctx context.Context, on bool) error
	// Show sends one frame (H.264, Annex B).
	Show(unit []byte, lasts time.Duration) error
	// Invite asks one more person to join. A call with one person becomes one with several.
	Invite(ctx context.Context, who string) error
	// Pictures are given frame by frame; gone is told whose camera went off, and wanted when the others need a whole
	// frame from here.
	Pictures(show func(Picture), gone func(who string), wanted func())
	// OnPeople is told who takes part, whenever that changes.
	OnPeople(fn func([]Person))
	// Sound is asked for 60 ms after the other, and given what the other person says.
	Sound(from meowcaller.AudioSource, to meowcaller.AudioSink)
	// OnState is told of each change, in order. The reason is the library's own word.
	OnState(fn func(state State, reason string))
}
