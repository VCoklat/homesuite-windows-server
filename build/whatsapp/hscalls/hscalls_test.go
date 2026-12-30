package hscalls

import (
	"context"
	"math"
	"net"
	"net/http"
	"net/url"
	"os"
	"slices"
	"sync"
	"testing"
	"time"

	"github.com/coder/websocket"
	"github.com/coder/websocket/wsjson"
	"github.com/pion/rtp"
	"github.com/pion/webrtc/v4"
	"github.com/rs/zerolog"
	"github.com/thesyncim/gopus"
)

// page plays the part of the chat page: a browser's end of the sound, and the words over the websocket.
type page struct {
	t      *testing.T
	ws     *websocket.Conn
	pc     *webrtc.PeerConnection
	track  *webrtc.TrackLocalStaticRTP
	up     chan struct{}
	mu     sync.Mutex
	states []State
	last   toThePage
	heard  []float32
	sent   int
	slow   bool // nothing but TCP
}

func testServer(t *testing.T) (*Server, string) {
	t.Helper()
	log := zerolog.New(zerolog.NewTestWriter(t)).Level(zerolog.InfoLevel)
	if os.Getenv("CALLS_DEBUG") != "" {
		log = log.Level(zerolog.DebugLevel)
	}
	s, err := start(log, "127.0.0.1:0", "0")
	if err != nil {
		t.Fatal(err)
	}
	address := net.JoinHostPort("127.0.0.1", itoa(s.port))
	s.port = s.studio.udp.LocalAddr().(*net.UDPAddr).Port // nobody passes it on here
	return s, address
}

func itoa(n int) string {
	if n < 10 {
		return string(rune('0' + n))
	}
	return itoa(n/10) + string(rune('0'+n%10))
}

func open(t *testing.T, address string, query url.Values) *page {
	t.Helper()
	// what the launcher adds; the port for TCP is the same as that for UDP here
	header := http.Header{"X-Homesuite-Ways": {"127.0.0.1"}, "X-Homesuite-Port": {query.Get("tcp")}}
	ws, _, err := websocket.Dial(t.Context(), "ws://"+address+"/hs-call/ws?"+query.Encode(), &websocket.DialOptions{HTTPHeader: header})
	if err != nil {
		t.Fatal(err)
	}
	p := &page{t: t, ws: ws}
	go func() {
		for {
			var msg toThePage
			if wsjson.Read(context.Background(), ws, &msg) != nil {
				return
			}
			p.mu.Lock()
			switch msg.Type {
			case "state":
				p.last = msg
				p.states = append(p.states, msg.State)
			case "answer":
				_ = p.pc.SetRemoteDescription(webrtc.SessionDescription{Type: webrtc.SDPTypeAnswer, SDP: msg.SDP})
			case "error":
				t.Error("the server says:", msg.Reason)
			}
			p.mu.Unlock()
		}
	}()
	return p
}

func (p *page) say(msg fromPage) {
	p.t.Helper()
	if err := wsjson.Write(context.Background(), p.ws, msg); err != nil {
		p.t.Error(err)
	}
}

// offer connects the sound, for the first time or again.
func (p *page) offer() {
	p.t.Helper()
	settings := webrtc.SettingEngine{}
	settings.SetIncludeLoopbackCandidate(true)
	if p.slow {
		settings.SetNetworkTypes([]webrtc.NetworkType{webrtc.NetworkTypeTCP4})
	}
	pc, err := webrtc.NewAPI(webrtc.WithSettingEngine(settings)).NewPeerConnection(webrtc.Configuration{})
	if err != nil {
		p.t.Fatal(err)
	}
	track, err := webrtc.NewTrackLocalStaticRTP(webrtc.RTPCodecCapability{MimeType: webrtc.MimeTypeOpus, ClockRate: 48000, Channels: 2}, "mic", "page")
	if err != nil {
		p.t.Fatal(err)
	}
	if _, err = pc.AddTrack(track); err != nil {
		p.t.Fatal(err)
	}
	up := make(chan struct{})
	var once sync.Once
	pc.OnConnectionStateChange(func(state webrtc.PeerConnectionState) {
		if state == webrtc.PeerConnectionStateConnected {
			once.Do(func() { close(up) })
		}
	})
	pc.OnTrack(func(track *webrtc.TrackRemote, _ *webrtc.RTPReceiver) {
		dec, _ := gopus.NewDecoder(gopus.DefaultDecoderConfig(rate, 1))
		out := make([]float32, 5760)
		for {
			packet, _, err := track.ReadRTP()
			if err != nil {
				return
			}
			if n, err := dec.Decode(packet.Payload, out); err == nil {
				p.mu.Lock()
				p.heard = append(p.heard, out[:n]...)
				p.mu.Unlock()
			}
		}
	})
	offer, err := pc.CreateOffer(nil)
	if err != nil {
		p.t.Fatal(err)
	}
	gathered := webrtc.GatheringCompletePromise(pc)
	if err = pc.SetLocalDescription(offer); err != nil {
		p.t.Fatal(err)
	}
	<-gathered
	p.mu.Lock()
	before := p.pc
	p.pc, p.track, p.up = pc, track, up
	p.mu.Unlock()
	if before != nil {
		_ = before.Close()
	}
	p.say(fromPage{Type: "offer", SDP: pc.LocalDescription().SDP})
	select {
	case <-up:
	case <-time.After(10 * time.Second):
		p.t.Fatal("the sound does not connect")
	}
}

// speak sends a tone for so long, as a browser does: 60 ms in a packet.
func (p *page) speak(hertz float64, length time.Duration) {
	enc, err := gopus.NewEncoder(gopus.EncoderConfig{SampleRate: rate, Channels: 1, Application: gopus.ApplicationVoIP})
	if err != nil {
		p.t.Fatal(err)
	}
	_ = enc.SetFrameSize(frame)
	_ = enc.SetBitrate(bitrate)
	buf := make([]byte, 1275)
	tick := time.NewTicker(60 * time.Millisecond)
	defer tick.Stop()
	for i := range int(length / (60 * time.Millisecond)) {
		pcm := make([]float32, frame)
		for k := range pcm {
			pcm[k] = float32(0.3 * math.Sin(2*math.Pi*hertz*float64(i*frame+k)/rate))
		}
		n, _ := enc.Encode(pcm, buf)
		_ = p.track.WriteRTP(&rtp.Packet{
			Header:  rtp.Header{Version: 2, SequenceNumber: uint16(p.sent), Timestamp: uint32(p.sent * frame * clock)},
			Payload: append([]byte(nil), buf[:n]...),
		})
		p.sent++
		<-tick.C
	}
}

func (p *page) wait(state State, patience time.Duration) toThePage {
	p.t.Helper()
	for end := time.Now().Add(patience); time.Now().Before(end); time.Sleep(10 * time.Millisecond) {
		p.mu.Lock()
		last := p.last
		p.mu.Unlock()
		if last.State == state {
			return last
		}
	}
	p.t.Fatalf("not %s but %v", state, p.states)
	return toThePage{}
}

// share of a tone in what was heard
func share(pcm []float32, hertz float64) float64 {
	var re, im, all float64
	for i, v := range pcm {
		a := 2 * math.Pi * hertz * float64(i) / rate
		re += float64(v) * math.Cos(a)
		im += float64(v) * math.Sin(a)
		all += float64(v) * float64(v)
	}
	if all == 0 {
		return 0
	}
	return 2 * (re*re + im*im) / float64(len(pcm)) / all
}

func (p *page) listen() []float32 {
	p.mu.Lock()
	defer p.mu.Unlock()
	heard := p.heard
	p.heard = nil
	return heard
}

// tone: was it heard for half a second at least?
func (p *page) tone(heard []float32, hertz float64) {
	p.t.Helper()
	best := 0.0
	for i := 0; i+rate/2 <= len(heard); i += rate / 10 {
		best = max(best, share(heard[i:i+rate/2], hertz))
	}
	if best < 0.9 {
		p.t.Errorf("%.0f Hz is only %.0f %% of the %.1f s heard", hertz, best*100, float64(len(heard))/rate)
	}
}

func TestCall(t *testing.T) {
	s, address := testServer(t)
	s.Add(EchoLine{User: "@saya:home.lan"})
	query := url.Values{"user": {"@saya:home.lan"}, "room": {"!teman"}}
	p := open(t, address, query)
	p.offer()
	id := p.wait(Active, 5*time.Second).ID
	p.speak(440, 2*time.Second)
	time.Sleep(1200 * time.Millisecond)
	p.tone(p.listen(), 440)

	// another network: the page connects its sound again, the call goes on
	p.offer()
	p.speak(700, 2*time.Second)
	time.Sleep(1200 * time.Millisecond)
	p.tone(p.listen(), 700)

	// the page is opened anew and finds its call
	_ = p.ws.CloseNow()
	_ = p.pc.Close()
	q := open(t, address, url.Values{"user": {"@saya:home.lan"}, "id": {id}})
	q.wait(Active, 2*time.Second)
	q.offer()
	q.speak(600, 2*time.Second)
	time.Sleep(1200 * time.Millisecond)
	q.tone(q.listen(), 600)

	// nobody else does
	if _, resp, err := websocket.Dial(t.Context(), "ws://"+address+"/hs-call/ws?"+url.Values{"user": {"@orang:home.lan"}, "id": {id}}.Encode(), nil); err == nil || resp.StatusCode != 404 {
		t.Error("somebody else's call can be opened")
	}
	q.say(fromPage{Type: "hangup"})
	if last := q.wait(Ended, 2*time.Second); last.Reason != "hangup" {
		t.Error("ended by", last.Reason)
	}
	p.mu.Lock()
	defer p.mu.Unlock()
	if !slices.Equal(slices.Compact(p.states), []State{Calling, Ringing, Connecting, Active}) {
		t.Error("the page saw", p.states)
	}
}

// A network, or a firewall, that lets no UDP through: the sound takes the page's own port.
func TestWithoutUDP(t *testing.T) {
	s, address := testServer(t)
	s.Add(EchoLine{User: "@saya:home.lan"})
	p := open(t, address, url.Values{"user": {"@saya:home.lan"}, "room": {"!teman"}, "tcp": {itoa(s.port)}})
	p.slow = true
	p.offer()
	p.wait(Active, 5*time.Second)
	p.speak(440, 2*time.Second)
	time.Sleep(1200 * time.Millisecond)
	p.tone(p.listen(), 440)
	p.say(fromPage{Type: "hangup"})
	p.wait(Ended, 2*time.Second)
}

func TestIncoming(t *testing.T) {
	s, address := testServer(t)
	line := EchoLine{User: "@saya:home.lan"}
	call := NewEchoCall("MASUK1")
	// the message in the chat was faster than the call
	time.AfterFunc(700*time.Millisecond, func() { s.Ring(line, call) })
	p := open(t, address, url.Values{"user": {"@saya:home.lan"}, "id": {"MASUK1"}})
	p.wait(Ringing, time.Second)
	p.offer()
	p.say(fromPage{Type: "accept"})
	p.wait(Active, 3*time.Second)
	p.speak(440, 1500*time.Millisecond)
	time.Sleep(1200 * time.Millisecond)
	p.tone(p.listen(), 440)
	call.GiveUp()
	p.wait(Ended, time.Second)

	// one that is not taken: the caller gives up, the page stops ringing
	other := NewEchoCall("MASUK2")
	s.Ring(line, other)
	q := open(t, address, url.Values{"user": {"@saya:home.lan"}, "id": {"MASUK2"}})
	q.wait(Ringing, time.Second)
	other.GiveUp()
	q.wait(Ended, time.Second)

	// and one that is declined here
	third := NewEchoCall("MASUK3")
	s.Ring(line, third)
	r := open(t, address, url.Values{"user": {"@saya:home.lan"}, "id": {"MASUK3"}})
	r.wait(Ringing, time.Second)
	r.say(fromPage{Type: "decline"})
	if last := r.wait(Ended, time.Second); last.Reason != "declined" {
		t.Error("ended by", last.Reason)
	}
}

// Late, lost, doubled and mixed-up packets, and pauses in which a browser sends nothing.
func TestInbound(t *testing.T) {
	enc, _ := gopus.NewEncoder(gopus.EncoderConfig{SampleRate: rate, Channels: 1, Application: gopus.ApplicationVoIP})
	_ = enc.SetFrameSize(frame)
	_ = enc.SetBitrate(bitrate)
	enc.SetFEC(true)
	_ = enc.SetPacketLoss(10)
	packet := func(i, at int) *rtp.Packet {
		pcm := make([]float32, frame)
		for k := range pcm {
			pcm[k] = float32(0.3 * math.Sin(2*math.Pi*440*float64(at*frame+k)/rate))
		}
		buf := make([]byte, 1275)
		n, err := enc.Encode(pcm, buf)
		if err != nil {
			t.Fatal(err)
		}
		return &rtp.Packet{Header: rtp.Header{SequenceNumber: uint16(65530 + i), Timestamp: uint32(at * frame * clock)}, Payload: buf[:n]}
	}
	in, err := newInbound()
	if err != nil {
		t.Fatal(err)
	}
	var packets []*rtp.Packet
	for i := range 40 {
		at := i
		if i >= 30 {
			at += 20 // 1.2 s of silence
		}
		packets = append(packets, packet(i, at))
	}
	var out []float32
	read := func() { f, _ := in.ReadFrame(); out = append(out, f...) }
	for i := 0; i < 30; i++ {
		switch i {
		case 10: // lost
		case 15:
			in.push(packets[16])
			in.push(packets[15])
			read()
		case 16:
		case 20:
			in.push(packets[20])
			in.push(packets[20])
		default:
			in.push(packets[i])
		}
		read()
	}
	p := &page{t: t}
	p.tone(out[2*frame:20*frame], 440)
	if n := len(in.waiting); n != 0 {
		t.Error("left over:", n)
	}
	for range 20 {
		read()
	}
	want := in.want
	out = nil
	for i := 30; i < 40; i++ {
		in.push(packets[i])
		read()
	}
	p.tone(out, 440)
	if in.want > want {
		t.Error("a pause counts as a bad network")
	}
	// all at once after the network was away: it is caught up, not played for seconds
	for i := range 40 {
		in.push(packet(40+i, 60+i))
	}
	if ms := len(in.pcm) * 1000 / rate; ms > 600 {
		t.Error("waits", ms, "ms")
	}
}

// A frame of somebody's camera takes a place, is told of, and gives the place back.
func TestGallery(t *testing.T) {
	g := &gallery{}
	told, asked := 0, make(chan struct{}, 8)
	g.changed = func() { told++ }
	sps := []byte{0, 0, 0, 1, 0x67, 1, 0, 0, 0, 1, 0x65, 2}
	if !whole(sps) || whole([]byte{0, 0, 0, 1, 0x41, 1, 2, 3}) {
		t.Error("a whole frame is not known as one")
	}
	again := func() { asked <- struct{}{} }
	g.show(Picture{Who: "a", Unit: []byte{0, 0, 1, 0x41, 1}, Stamp: 1, Again: again})
	select {
	case <-asked:
	case <-time.After(time.Second):
		t.Error("nobody asked for a whole frame")
	}
	for i, who := range []string{"a", "b", "c", "d", "e"} {
		g.show(Picture{Who: who, Unit: sps, Stamp: uint32(9000 * i), Turn: i & 1})
	}
	if slot, turn, ok := g.at("b"); !ok || slot != 1 || turn != 1 {
		t.Error("b is at", slot, turn, ok)
	}
	if _, _, ok := g.at("e"); ok || len(g.names()) != slots {
		t.Error("there is room for", slots, "only")
	}
	g.gone("b")
	g.show(Picture{Who: "e", Unit: sps})
	if slot, _, ok := g.at("e"); !ok || slot != 1 {
		t.Error("e did not get the free place")
	}
	if told != 6 {
		t.Error("told", told, "times")
	}
}

func TestGroup(t *testing.T) {
	s, address := testServer(t)
	s.Add(EchoLine{User: "@saya:home.lan"})
	p := open(t, address, url.Values{"user": {"@saya:home.lan"}, "room": {"!grup1"}, "who": {"budi,cici"}})
	p.offer()
	p.wait(Active, 5*time.Second)
	people := func() (names []string) {
		p.mu.Lock()
		defer p.mu.Unlock()
		for _, one := range p.last.People {
			names = append(names, one.ID)
		}
		return
	}
	if got := people(); !slices.Equal(got, []string{"budi", "cici"}) || !p.last.Group {
		t.Error("in the call:", got)
	}
	p.say(fromPage{Type: "invite", Who: "ani"})
	time.Sleep(300 * time.Millisecond)
	if got := people(); !slices.Contains(got, "ani") {
		t.Error("ani was asked, and there are", got)
	}
	p.say(fromPage{Type: "hangup"})
	p.wait(Ended, 2*time.Second)

	// a call with one becomes one with several
	q := open(t, address, url.Values{"user": {"@saya:home.lan"}, "room": {"!teman"}})
	q.offer()
	q.wait(Active, 5*time.Second)
	if q.last.Group {
		t.Error("a call with one is no group")
	}
	q.say(fromPage{Type: "invite", Who: "budi"})
	time.Sleep(300 * time.Millisecond)
	q.mu.Lock()
	if !q.last.Group || len(q.last.People) != 2 {
		t.Error("after asking budi:", q.last.People)
	}
	q.mu.Unlock()
	q.say(fromPage{Type: "hangup"})
	q.wait(Ended, 2*time.Second)
}

type silentCall struct {
	Call
	over func(string)
}

func (c silentCall) Group() bool  { return false }
func (c silentCall) Peer() string { return "x" }

// the library says at once that it ended because this side hung up
func (c silentCall) HangUp() error { c.over("hangup"); return nil }

func TestCallThatStaysSilentSaysWhy(t *testing.T) {
	s, _ := testServer(t)
	c, err := s.newSession("@a:b", newID(), Ringing)
	if err != nil {
		t.Fatal(err)
	}
	c.mu.Lock()
	c.call, c.state = silentCall{over: c.over}, Connecting
	c.mu.Unlock()
	c.unheard()
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.state != Ended || c.reason != "relay" {
		t.Fatal(c.state, c.reason)
	}
}

func TestAPictureStandsUpright(t *testing.T) {
	for said, turn := range []int{0, 3, 2, 1} {
		if got := Upright(said); got != turn {
			t.Errorf("%d: %d quarters, not %d", said, got, turn)
		}
	}
}
