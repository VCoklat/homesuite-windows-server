package hscalls

import (
	"sync"
	"time"

	"github.com/pion/rtcp"
	"github.com/pion/rtp"
	"github.com/pion/rtp/codecs"
	"github.com/pion/webrtc/v4"
	sample "github.com/pion/webrtc/v4/pkg/media"
	"github.com/pion/webrtc/v4/pkg/media/samplebuilder"
	"github.com/rs/zerolog"
)

const (
	// WhatsApp's pictures are H.264, and so are the page's: nothing is unpacked on this PC
	h264Settings = "level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42e01f"
	h264Clock    = 90000
	// a page that shows pictures makes room for so many people at once
	slots = 4
	// a place is free again when nothing came for it for so long
	idle = 4 * time.Second
)

var h264 = webrtc.RTPCodecCapability{MimeType: webrtc.MimeTypeH264, ClockRate: h264Clock, SDPFmtpLine: h264Settings}

// Picture is one frame of somebody's camera.
type Picture struct {
	// Who is the Person's ID
	Who string
	// Unit is the frame in H.264 (Annex B)
	Unit []byte
	// Stamp counts in 90 kHz
	Stamp uint32
	// Turn: so many quarters clockwise and it stands upright
	Turn int
	// Again asks for a frame that needs no earlier ones
	Again func()
}

// Upright says how to turn a picture. WhatsApp counts how far the phone turned it, clockwise, and not how to turn it back:
// a phone held upright says 1 and stood on its head here (a call of 2026-12-31).
func Upright(orientation int) int {
	return (4 - orientation&3) & 3
}

// whole: can this frame be shown without the ones before it?
func whole(unit []byte) bool {
	for i := 0; i+3 < len(unit); i++ {
		if unit[i] == 0 && unit[i+1] == 0 && unit[i+2] == 1 {
			if kind := unit[i+3] & 0x1f; kind == 5 || kind == 7 {
				return true
			}
			i += 3
		}
	}
	return false
}

// place is where one person's picture goes on the page.
type place struct {
	who   string
	turn  int
	last  time.Time
	stamp uint32
	since time.Time // of the first frame, until a whole one has come
	told  bool      // the log knows that none came
	open  bool      // a whole frame has come
	asked time.Time
	again func()
}

// gallery gives the people whose cameras are on the places of the page.
type gallery struct {
	log    zerolog.Logger
	mu     sync.Mutex
	failed bool // a frame could not be given to the page, and the log knows
	places [slots]place
	tracks []*webrtc.TrackLocalStaticSample
	// how many came, and how many were given to the page
	came, given int
	// changed is told when somebody has a place, lost it or turned the phone
	changed func()
}

// ask for a whole frame, once in a second at most. The caller holds the lock.
func (p *place) ask(now time.Time) {
	if p.again != nil && now.Sub(p.asked) > time.Second {
		p.asked = now
		go p.again()
	}
}

func (g *gallery) show(pic Picture) {
	now := time.Now()
	g.mu.Lock()
	g.came++
	at, free := -1, -1
	for i := range g.places {
		p := &g.places[i]
		if p.who == pic.Who && p.who != "" {
			at = i
			break
		}
		if free < 0 && (p.who == "" || now.Sub(p.last) > idle) {
			free = i
		}
	}
	changed := false
	if at < 0 {
		if free < 0 {
			g.mu.Unlock()
			return
		}
		at = free
		g.places[at] = place{who: pic.Who, turn: pic.Turn, stamp: pic.Stamp, since: now}
		g.log.Info().Int("place", at).Int("turn", pic.Turn).Int("bytes", len(pic.Unit)).Msg("The first picture of somebody's camera came")
		changed = true
	}
	p := &g.places[at]
	changed = changed || p.turn != pic.Turn
	p.turn, p.last, p.again = pic.Turn, now, pic.Again
	if !p.open {
		p.open = whole(pic.Unit)
		if p.open {
			g.log.Info().Int("place", at).Dur("after", now.Sub(p.since)).Msg("The picture can be shown")
		} else {
			p.ask(now)
			if !p.told && now.Sub(p.since) > 5*time.Second {
				p.told = true
				g.log.Warn().Int("place", at).Msg("Pictures come, but none that can be shown without the ones before it")
			}
		}
	}
	var track *webrtc.TrackLocalStaticSample
	if p.open && at < len(g.tracks) {
		track = g.tracks[at]
		g.given++
	}
	lasts := time.Duration(int32(pic.Stamp-p.stamp)) * time.Second / h264Clock
	if lasts <= 0 || lasts > time.Second {
		lasts = 66 * time.Millisecond
	}
	p.stamp = pic.Stamp
	tell := g.changed
	g.mu.Unlock()
	if changed && tell != nil {
		tell()
	}
	if track != nil {
		if err := track.WriteSample(sample.Sample{Data: pic.Unit, Duration: lasts}); err != nil {
			g.mu.Lock()
			first := !g.failed
			g.failed = true
			g.mu.Unlock()
			if first {
				g.log.Warn().Err(err).Msg("A picture could not be given to the page")
			}
		}
	}
}

// gone: this person's camera is off. Without a name, whoever has sent nothing for a while.
func (g *gallery) gone(who string) {
	now := time.Now()
	g.mu.Lock()
	changed := false
	for i := range g.places {
		if p := &g.places[i]; p.who != "" && (p.who == who || who == "" && now.Sub(p.last) > idle) {
			*p = place{}
			changed = true
		}
	}
	tell := g.changed
	g.mu.Unlock()
	if changed && tell != nil {
		tell()
	}
}

// at says which place somebody has, and how the picture is turned.
func (g *gallery) at(who string) (slot, turn int, ok bool) {
	g.mu.Lock()
	defer g.mu.Unlock()
	for i, p := range g.places {
		if p.who == who && who != "" {
			return i, p.turn, true
		}
	}
	return 0, 0, false
}

func (g *gallery) names() []string {
	g.mu.Lock()
	defer g.mu.Unlock()
	var out []string
	for _, p := range g.places {
		if p.who != "" {
			out = append(out, p.who)
		}
	}
	return out
}

// to is where the pictures go from now on: a page that was opened anew needs whole frames first.
func (g *gallery) to(tracks []*webrtc.TrackLocalStaticSample) {
	g.mu.Lock()
	defer g.mu.Unlock()
	g.tracks = tracks
	now := time.Now()
	for i := range g.places {
		g.places[i].open = false
		g.places[i].ask(now)
	}
}

func (g *gallery) told() (came, given int) {
	g.mu.Lock()
	defer g.mu.Unlock()
	return g.came, g.given
}

// want: the page lost something of this place.
func (g *gallery) want(slot int) {
	g.mu.Lock()
	defer g.mu.Unlock()
	g.places[slot].ask(time.Now())
}

// answers reads what the page says of a picture that it is sent.
func (g *gallery) answers(sender *webrtc.RTPSender, slot int) {
	for {
		packets, _, err := sender.ReadRTCP()
		if err != nil {
			return
		}
		for _, packet := range packets {
			switch packet.(type) {
			case *rtcp.PictureLossIndication, *rtcp.FullIntraRequest:
				g.want(slot)
			}
		}
	}
}

// camera puts the page's packets together to frames.
type camera struct {
	build *samplebuilder.SampleBuilder
}

func newCamera() *camera {
	return &camera{samplebuilder.New(128, &codecs.H264Packet{}, h264Clock)}
}

// push returns the frames that are complete now, and whether something was lost before one of them.
func (c *camera) push(packet *rtp.Packet) (frames []*sample.Sample, lost bool) {
	c.build.Push(packet)
	for {
		one := c.build.Pop()
		if one == nil {
			return
		}
		lost = lost || one.PrevDroppedPackets > 0
		if len(one.Data) > 0 {
			frames = append(frames, one)
		}
	}
}
