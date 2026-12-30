package meowcaller

import (
	"context"
	"encoding/binary"
	"errors"
	"sync"
	"testing"
	"time"

	"github.com/purpshell/meowcaller/stun"
	"github.com/rs/zerolog"
)

type relayForTest struct {
	in   chan []byte
	gone chan struct{}
	once sync.Once
	mu   sync.Mutex
	out  []string
	full bool
}

func newRelayForTest() *relayForTest {
	return &relayForTest{in: make(chan []byte, 16), gone: make(chan struct{})}
}
func (r *relayForTest) Send(p []byte) (int, error) {
	r.mu.Lock()
	defer r.mu.Unlock()
	r.out = append(r.out, string(p))
	return len(p), nil
}
func (r *relayForTest) Recv(buf []byte) (int, error) {
	select {
	case p := <-r.in:
		return copy(buf, p), nil
	case <-r.gone:
		return 0, errors.New("gone")
	}
}
func (r *relayForTest) BufferedAmount() uint64 {
	if r.full {
		return 1 << 30
	}
	return 0
}
func (r *relayForTest) Close() error { r.once.Do(func() { close(r.gone) }); return nil }
func (r *relayForTest) got(what string) (n int) {
	r.mu.Lock()
	defer r.mu.Unlock()
	for _, p := range r.out {
		if p == what {
			n++
		}
	}
	return
}

func soundPacket(ssrc uint32, seq uint16) []byte {
	p := make([]byte, 40)
	p[0], p[1] = 0x80, 120
	binary.BigEndian.PutUint16(p[2:], seq)
	binary.BigEndian.PutUint32(p[8:], ssrc)
	return p
}

func until(t *testing.T, what string, ok func() bool) {
	t.Helper()
	for end := time.Now().Add(5 * time.Second); time.Now().Before(end); time.Sleep(time.Millisecond) {
		if ok() {
			return
		}
	}
	t.Fatal(what)
}

// The phone says a few words through the first relay and goes on through another one, as it does after the election.
func TestTheSoundIsHeardAfterThePhoneMovesToAnotherRelay(t *testing.T) {
	ctx, stop := context.WithCancel(context.Background())
	defer stop()
	rd := relaysForTest()
	first, second := newRelayForTest(), newRelayForTest()
	link := newRelayLink(first, &rd.endpoints[0])
	inbox := make(chan relayPacket, 16)
	go readRelay(ctx, link, inbox)
	tries := 0
	go joinRelaySide(ctx, link, &rd.endpoints[2], []byte("k"), inbox, func(context.Context) (relayChannel, []byte, [][]byte, error) {
		if tries++; tries == 1 {
			return nil, nil, nil, errors.New("not at the first try")
		}
		return second, []byte("token of the second"), [][]byte{soundPacket(7, 1)}, nil
	}, time.Millisecond, 5*time.Millisecond, zerolog.Nop())
	until(t, "joined", func() bool { link.sides.mu.RLock(); defer link.sides.mu.RUnlock(); return len(link.sides.all) == 1 })

	first.in <- soundPacket(7, 1)
	first.in <- soundPacket(7, 2)
	for seq := uint16(2); seq < 8; seq++ {
		second.in <- soundPacket(7, seq)
	}
	seen, heard, played := seenPackets{}, relaysHeard{}, map[uint16]int{}
	for range 9 {
		select {
		case p := <-inbox:
			seq := binary.BigEndian.Uint16(p.data[2:])
			if !seen.again(7, seq, 0) {
				played[seq]++
				heard.through(p.from)
			}
		case <-time.After(5 * time.Second):
			t.Fatal("nothing more comes", played)
		}
	}
	if len(played) != 7 || heard.at != &rd.endpoints[2] {
		t.Fatal(played, heard)
	}

	// what is sent goes to both, but no relay gets what is for another
	if _, err := link.sendAudio([]byte("sound")); err != nil {
		t.Fatal(err)
	}
	_, _ = link.sendVideoForGeneration([]byte("picture"), 0)
	_, _ = link.sendReport([]byte("report"))
	_, _ = link.Send([]byte("token of the first"))
	if err := link.enqueueVideoFeedback(0, func() ([]byte, error) { return []byte("a whole picture, please"), nil }); err != nil {
		t.Fatal(err)
	}
	for _, what := range []string{"sound", "picture", "report", "a whole picture, please"} {
		if first.got(what) != 1 || second.got(what) != 1 {
			t.Fatal(what, first.got(what), second.got(what))
		}
	}
	until(t, "kept", func() bool { return second.got("token of the second") > 1 })
	if second.got("token of the first") != 0 || first.got("token of the second") != 0 {
		t.Fatal("a token went to another relay")
	}
	_ = link.Close()
	for _, r := range []*relayForTest{first, second} {
		select {
		case <-r.gone:
		case <-time.After(5 * time.Second):
			t.Fatal("a relay stays open")
		}
	}
}

func TestAFurtherRelayThatIsFullHoldsNobodyUp(t *testing.T) {
	first, second := newRelayForTest(), newRelayForTest()
	second.full = true
	link := newRelayLink(first, &relayEndpoint{})
	link.sides.add(&relaySide{ch: second})
	if _, err := link.sendAudio([]byte("sound")); err != nil || first.got("sound") != 1 || second.got("sound") != 0 {
		t.Fatal(err)
	}
	link.sides.close()
	if link.sides.add(&relaySide{ch: newRelayForTest()}) {
		t.Fatal("added after the end")
	}
}

func TestAPacketIsTakenOnce(t *testing.T) {
	s := seenPackets{}
	for i := 0; i < 70000; i++ {
		if s.again(1, uint16(i), 0) || !s.again(1, uint16(i), 0) {
			t.Fatal(i)
		}
	}
	if s.again(2, 0, 0) {
		t.Fatal("another voice")
	}
}

func TestAFurtherRelayIsAnswered(t *testing.T) {
	ctx, stop := context.WithCancel(context.Background())
	defer stop()
	r := newRelayForTest()
	ask := make([]byte, 20)
	binary.BigEndian.PutUint16(ask, stun.MsgBindingRequest)
	binary.BigEndian.PutUint32(ask[4:], 0x2112A442)
	r.in <- ask
	link := newRelayLink(newRelayForTest(), &relayEndpoint{})
	go func() {
		_ = (&relaySide{ch: r, endpoint: &relayEndpoint{}}).run(ctx, link, []byte("k"), []byte("a"), nil, make(chan relayPacket), time.Hour)
	}()
	until(t, "answered", func() bool {
		r.mu.Lock()
		defer r.mu.Unlock()
		return len(r.out) == 1 && binary.BigEndian.Uint16([]byte(r.out[0])) == stun.MsgBindingSuccess
	})
}
