package meowcaller

import (
	"context"
	"errors"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/rs/zerolog"
	"go.mau.fi/whatsmeow"
	waBinary "go.mau.fi/whatsmeow/binary"
	"go.mau.fi/whatsmeow/types"
	"go.mau.fi/whatsmeow/types/events"
)

func relaysForTest() *relayData {
	ep := func(name, ip string, port uint16, token uint32, fna bool) relayEndpoint {
		return relayEndpoint{relayName: name, tokenID: token, isFNA: fna, addresses: []relayAddress{{ipv4: ip, port: port}}}
	}
	return &relayData{relayKeyASCII: []byte("k"), relayTokens: [][]byte{[]byte("a"), []byte("b"), nil}, endpoints: []relayEndpoint{
		ep("fcgk", "10.0.0.1", 3480, 0, true), ep("fcgk", "10.0.0.1", 3478, 0, true), ep("sin", "10.0.0.2", 3478, 1, false),
		ep("none", "10.0.0.3", 3478, 2, false), ep("kul", "10.0.0.4", 3478, 1, false), ep("fsub", "10.0.0.5", 3478, 0, true),
	}}
}

func names(l []*relayEndpoint) (out string) {
	for _, ep := range l {
		out += ep.relayName + " "
	}
	return
}

func TestTheOrderOfRelays(t *testing.T) {
	rd, e := relaysForTest(), &engine{}
	usual := mediaRelayCandidates(rd, true, false)
	if got := names(nextRelays(rd, usual[0])); got != "sin kul fsub fcgk " {
		t.Fatal(got)
	}
	if got := names(e.likelyRelaysFirst(rd, true, usual)); got != names(usual) {
		t.Fatal(got)
	}
	// what was heard for calls that came in says nothing about the others
	e.heardThrough(true, &rd.endpoints[2])
	if got := e.likelyRelaysFirst(rd, true, usual); got[0].relayName != "sin" || got[2] != usual[0] {
		t.Fatal(names(got))
	}
	e.heardThrough(false, &rd.endpoints[2])
	out := mediaRelayCandidates(rd, false, false)
	if got := names(e.likelyRelaysFirst(rd, false, out)); got != names(out) {
		t.Fatal(got)
	}
	one := &relayData{relayKeyASCII: rd.relayKeyASCII, relayTokens: rd.relayTokens, endpoints: rd.endpoints[:2]}
	if got := nextRelays(one, &one.endpoints[0]); got != nil {
		t.Fatal(names(got))
	}
}

func TestSearchingEndsWithTheFirstSound(t *testing.T) {
	rd := relaysForTest()
	var heard bool
	var tried string
	searchRelay(context.Background(), time.Millisecond, nextRelays(rd, &rd.endpoints[0]), func() bool { return heard }, func(ep *relayEndpoint) error {
		tried += ep.relayName + " "
		heard = ep.relayName == "kul"
		return errors.New("said, and gone on")
	}, zerolog.Nop())
	if tried != "sin kul " {
		t.Fatal(tried)
	}
	tried, heard = "", false
	ctx, stop := context.WithCancel(context.Background())
	searchRelay(ctx, time.Millisecond, nextRelays(rd, &rd.endpoints[0]), func() bool { return false }, func(ep *relayEndpoint) error {
		tried += ep.relayName + " "
		stop()
		return nil
	}, zerolog.Nop())
	if tried != "sin " {
		t.Fatal(tried)
	}
}

type channelForTest struct {
	closed atomic.Bool
	sent   atomic.Int64
}

func (c *channelForTest) Send(p []byte) (int, error) {
	time.Sleep(50 * time.Microsecond)
	if c.closed.Load() {
		return 0, errors.New("closed")
	}
	c.sent.Add(1)
	return len(p), nil
}
func (c *channelForTest) Recv([]byte) (int, error) { select {} }
func (c *channelForTest) BufferedAmount() uint64   { return 0 }
func (c *channelForTest) Close() error             { c.closed.Store(true); return nil }

// The microphone goes on while the relay changes: none of its packets may fail, or the call would end.
func TestNoPacketFailsWhileTheRelayChanges(t *testing.T) {
	link := newRelayLink(&channelForTest{}, &relayEndpoint{})
	allocation := newGroupRelayAllocateStateWithHBHFEC([]byte("first"), []byte("k"), [2]uint32{})
	stop := make(chan struct{})
	var wg sync.WaitGroup
	for range 4 {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for {
				select {
				case <-stop:
					return
				default:
				}
				if _, err := link.sendAudio([]byte("sound")); err != nil {
					t.Error(err)
					return
				}
				if err := allocation.SendCurrent(func(p []byte) error { _, err := link.Send(p); return err }); err != nil {
					t.Error(err)
					return
				}
			}
		}()
	}
	var last *channelForTest
	for range 50 {
		last = &channelForTest{}
		var retired relayChannel
		if err := allocation.replace([]byte("next"), func() (err error) {
			retired, err = link.install(last, &relayEndpoint{})
			return err
		}); err != nil {
			t.Fatal(err)
		}
		link.retire(retired)
		if !retired.(*channelForTest).closed.Load() {
			t.Fatal("the old one stays open")
		}
		time.Sleep(time.Millisecond)
	}
	close(stop)
	wg.Wait()
	if last.sent.Load() == 0 || string(allocation.Current()) != "next" {
		t.Fatal("nothing went through the last one")
	}
}

func incomingForTest(t *testing.T) (*engine, *engineCall, *[]waBinary.Node) {
	t.Helper()
	peer := types.NewJID("111", types.HiddenUserServer)
	peer.Device = 84
	eng := NewClient(&whatsmeow.Client{}).eng
	sent := &[]waBinary.Node{}
	eng.sendCallNode = func(_ context.Context, node waBinary.Node) error {
		*sent = append(*sent, node)
		return nil
	}
	call := &Call{eng: eng, id: "CALL", peer: peer, phase: CallPhaseRinging}
	m := &engineCall{call: call, direction: CallDirectionIncoming, from: peer, creator: peer}
	m.relay = parseRelayData(&waBinary.Node{Tag: "relay", Content: []waBinary.Node{
		{Tag: "key", Content: []byte("key")},
		{Tag: "token", Attrs: waBinary.Attrs{"id": "0"}, Content: []byte("one")},
		{Tag: "token", Attrs: waBinary.Attrs{"id": "1"}, Content: []byte("two")},
		{Tag: "te2", Attrs: waBinary.Attrs{"relay_name": "sin", "token_id": "0", "auth_token_id": "1", "c2r_rtt": "17"}, Content: []byte{10, 0, 0, 2, 0x0d, 0x96}},
		{Tag: "te2", Attrs: waBinary.Attrs{"relay_name": "fcgk", "xtoken_id": "1", "is_fna": "1"}, Content: []byte{10, 0, 0, 1, 0x0d, 0x98}},
	}})
	eng.calls["CALL"] = m
	return eng, m, sent
}

func (e *engine) theyNameTheirs(peer types.JID) {
	e.onRelayLatency(&events.CallRelayLatency{BasicCallMeta: types.BasicCallMeta{From: peer, CallCreator: peer, CallID: "CALL"},
		Data: &waBinary.Node{Tag: "call", Content: []waBinary.Node{{Tag: "relaylatency", Content: []waBinary.Node{
			{Tag: "te", Attrs: waBinary.Attrs{"latency": "33554442", "relay_name": "theirs"}, Content: []byte{9, 9, 9, 9, 1, 1}},
			{Tag: "te", Attrs: waBinary.Attrs{"xlatency": "33554482", "relay_name": "far"}, Content: []byte{8, 8, 8, 8, 1, 1}},
		}}}}})
}

func TestTheCallerIsToldOfOurRelayAndNotOfItsOwn(t *testing.T) {
	eng, m, sent := incomingForTest(t)
	eng.theyNameTheirs(m.from)
	eng.theyNameTheirs(m.from)
	if len(*sent) != 1 {
		t.Fatalf("said %d times", len(*sent))
	}
	node := (*sent)[0]
	te := findChild(&node, "te")
	at := te.AttrGetter()
	// the relay that connectAndAllocate begins with, of another region, without a word on how far it is
	if at.String("relay_name") != "fcgk" || decodeLatency(at.String("xlatency")) != usualRelayRTT || at.OptionalString("latency") != "" ||
		string(nodeBytes(te)) != string([]byte{10, 0, 0, 1, 0x0d, 0x98}) || node.AttrGetter().JID("to") != m.from {
		t.Fatal(node)
	}
	// once another kind was heard, that one is joined first, and said
	eng.heardThrough(true, &m.relay.endpoints[0])
	m.ownRelaySaid = false
	eng.theyNameTheirs(m.from)
	node = (*sent)[1]
	te = findChild(&node, "te")
	at = te.AttrGetter()
	if at.String("relay_name") != "sin" || decodeLatency(at.String("latency")) != 17 || eng.firstRelay(m.relay, true).relayName != "sin" {
		t.Fatal(node)
	}
	// not somebody else's call
	m.ownRelaySaid = false
	eng.theyNameTheirs(types.NewJID("222", types.HiddenUserServer))
	if len(*sent) != 2 {
		t.Fatal("answered a stranger")
	}
}

func TestAnAnswerThatDidNotLeaveIsSaidAgain(t *testing.T) {
	eng, m, sent := incomingForTest(t)
	works := eng.sendCallNode
	eng.sendCallNode = func(context.Context, waBinary.Node) error { return errors.New("offline") }
	eng.theyNameTheirs(m.from)
	eng.sendCallNode = works
	eng.theyNameTheirs(m.from)
	if len(*sent) != 1 {
		t.Fatal(len(*sent))
	}
}

func TestACallThatEndedElsewhereStopsRinging(t *testing.T) {
	eng, m, _ := incomingForTest(t)
	over := func(from types.JID, attrs waBinary.Attrs) {
		eng.onOffer(&events.CallOffer{BasicCallMeta: types.BasicCallMeta{From: from, CallCreator: from, CallID: "CALL"}, Data: &waBinary.Node{Tag: "offer", Attrs: attrs}})
	}
	over(m.from, waBinary.Attrs{})
	over(types.NewJID("222", types.HiddenUserServer), waBinary.Attrs{"is_call_ended": "1"})
	if m.call.State() != CallPhaseRinging {
		t.Fatal(m.call.State())
	}
	over(m.from, waBinary.Attrs{"is_call_ended": "1", "terminate_reason": "accepted_elsewhere"})
	if m.call.State() != CallPhaseEnded {
		t.Fatal(m.call.State())
	}
}
