package hscalls

import (
	"context"
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/purpshell/meowcaller"
)

// EchoLine is a line to nobody, to try everything but WhatsApp itself: it rings for a moment, is taken, and gives back
// what is said a second later. The build tests with it.
type EchoLine struct{ User string }

// Owner is the user that the test signs in with.
func (l EchoLine) Owner() string { return l.User }

// Check: everybody can be called.
func (l EchoLine) Check(_ context.Context, room string) (bool, error) { return isGroup(room), nil }

func isGroup(room string) bool { return strings.HasPrefix(room, "!grup") }

var echoes = []Person{{ID: "ani", Name: "Ani"}, {ID: "budi", Name: "Budi"}, {ID: "cici", Name: "Cici", Number: "+62 812"}}

// People are three that do not exist.
func (l EchoLine) People(context.Context, string, bool) ([]Person, error) { return echoes, nil }

// Dial calls nobody.
func (l EchoLine) Dial(_ context.Context, room string, wish Wish) (Call, error) {
	c := NewEchoCall(newID())
	c.video = wish.Video
	if isGroup(room) {
		for _, who := range wish.Who {
			_ = c.Invite(context.Background(), who)
		}
	}
	time.AfterFunc(500*time.Millisecond, func() { c.say(Ringing, "") })
	time.AfterFunc(1500*time.Millisecond, c.begin)
	return c, nil
}

// EchoCall is a call with oneself.
type EchoCall struct {
	id   string
	mu   sync.Mutex
	from meowcaller.AudioSource
	to   meowcaller.AudioSink
	tell func(State, string)
	stop chan struct{}
	over sync.Once

	video  bool
	people []Person
	show   func(Picture)
	gone   func(string)
	wanted func()
	joined func([]Person)
	stamp  uint32
}

// NewEchoCall is one that nobody has taken yet.
func NewEchoCall(id string) *EchoCall { return &EchoCall{id: id, stop: make(chan struct{})} }

func (c *EchoCall) ID() string   { return c.id }
func (c *EchoCall) Video() bool  { return c.video }
func (c *EchoCall) Peer() string { return "ani" }
func (c *EchoCall) Group() bool {
	c.mu.Lock()
	defer c.mu.Unlock()
	return len(c.people) > 0
}

// Invite: whoever is asked comes at once.
func (c *EchoCall) Invite(_ context.Context, who string) error {
	c.mu.Lock()
	if len(c.people) == 0 && who != "ani" && c.tell != nil {
		c.people = append(c.people, Person{ID: "ani", Name: "Ani", Here: true})
	}
	for _, p := range echoes {
		if p.ID == who {
			p.Here = true
			c.people = append(c.people, p)
		}
	}
	people, joined := slices.Clone(c.people), c.joined
	c.mu.Unlock()
	if joined != nil {
		joined(people)
	}
	return nil
}

func (c *EchoCall) OnPeople(fn func([]Person)) {
	c.mu.Lock()
	c.joined = fn
	people := slices.Clone(c.people)
	c.mu.Unlock()
	if len(people) > 0 {
		fn(people)
	}
}

func (c *EchoCall) Pictures(show func(Picture), gone func(string), wanted func()) {
	c.mu.Lock()
	c.show, c.gone, c.wanted = show, gone, wanted
	c.mu.Unlock()
}

// Camera: a mirror needs a whole frame first, and shows nothing when there is nothing.
func (c *EchoCall) Camera(_ context.Context, on bool) error {
	c.mu.Lock()
	gone, wanted := c.gone, c.wanted
	c.mu.Unlock()
	if on && wanted != nil {
		wanted()
	} else if !on && gone != nil {
		gone("ani")
		gone("budi")
		gone("cici")
	}
	return nil
}

// Show gives the picture back, as that of everybody who is there.
func (c *EchoCall) Show(unit []byte, lasts time.Duration) error {
	c.mu.Lock()
	c.stamp += uint32(lasts * h264Clock / time.Second)
	who := []string{"ani"}
	for _, p := range c.people {
		if p.ID != "ani" {
			who = append(who, p.ID)
		}
	}
	show, wanted, stamp := c.show, c.wanted, c.stamp
	c.mu.Unlock()
	for i, id := range who {
		show(Picture{Who: id, Unit: unit, Stamp: stamp, Turn: i % 2, Again: wanted})
	}
	return nil
}

func (c *EchoCall) Sound(from meowcaller.AudioSource, to meowcaller.AudioSink) {
	c.mu.Lock()
	c.from, c.to = from, to
	c.mu.Unlock()
}

func (c *EchoCall) OnState(fn func(State, string)) {
	c.mu.Lock()
	c.tell = fn
	c.mu.Unlock()
}

func (c *EchoCall) say(state State, reason string) {
	c.mu.Lock()
	tell := c.tell
	c.mu.Unlock()
	if tell != nil {
		tell(state, reason)
	}
}

func (c *EchoCall) begin() {
	select {
	case <-c.stop:
		return
	default:
	}
	c.say(Connecting, "")
	c.say(Active, "")
	go func() {
		var late [][]float32
		tick := time.NewTicker(60 * time.Millisecond)
		defer tick.Stop()
		for {
			select {
			case <-c.stop:
				return
			case <-tick.C:
			}
			c.mu.Lock()
			from, to := c.from, c.to
			c.mu.Unlock()
			said, err := from.ReadFrame()
			if err != nil {
				return
			}
			late = append(late, said)
			if len(late) > 16 {
				_ = to.WriteFrame(late[0])
				late = late[1:]
			}
		}
	}()
}

func (c *EchoCall) Accept(context.Context) error { go c.begin(); return nil }
func (c *EchoCall) Decline() error               { return c.HangUp() }
func (c *EchoCall) Leave() error                 { return c.HangUp() }
func (c *EchoCall) HangUp() error {
	c.over.Do(func() { close(c.stop) })
	return nil
}
func (c *EchoCall) Mute(context.Context, bool) error { return nil }

// GiveUp is the other side putting the receiver down.
func (c *EchoCall) GiveUp() { _ = c.HangUp(); c.say(Ended, "hangup") }
