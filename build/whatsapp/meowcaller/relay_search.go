package meowcaller

import (
	"context"
	"encoding/binary"
	"net"
	"strconv"
	"time"

	"github.com/purpshell/meowcaller/signaling"
	"github.com/rs/zerolog"
	waBinary "go.mau.fi/whatsmeow/binary"
	"go.mau.fi/whatsmeow/types/events"
)

// HomeSuite: which relay carries the other side's sound is not to be read from the offer. One line of the library says
// the one marked is_fna, another says never that one; it depends on the networks of the two. So a direct call that hears
// nothing goes on to the next relay of the offer, and the kind that worked is the first choice for the next call.
//
// The caller is told which relay that is: until 0.12.5 its own list was sent back to it, and where this side joined a
// relay that is not on it, nobody brought the two together (after https://github.com/purpshell/meowcaller/pull/74).

const (
	// so long nothing is heard before the next relay is tried
	relaySearchWait = 4 * time.Second
	// how long it may take to connect to one
	relaySearchDial = 6 * time.Second
	// every relay is tried so often: the other side may have begun later
	relaySearchRounds = 2
)

// usableRelays are the endpoints of an offer that can be connected to, each once.
func usableRelays(rd *relayData) []*relayEndpoint {
	if rd == nil {
		return nil
	}
	type key struct {
		addr  relayAddress
		token uint32
	}
	seen := map[key]bool{}
	var out []*relayEndpoint
	for i := range rd.endpoints {
		ep := &rd.endpoints[i]
		if !usableRelayEndpoint(rd, ep) {
			continue
		}
		k := key{ep.addresses[0], ep.tokenID}
		if !seen[k] {
			seen[k] = true
			out = append(out, ep)
		}
	}
	return out
}

func sameRelay(a, b *relayEndpoint) bool {
	return a != nil && b != nil && len(a.addresses) > 0 && len(b.addresses) > 0 &&
		a.addresses[0].ipv4 == b.addresses[0].ipv4 && a.tokenID == b.tokenID
}

// nextRelays is the order in which the others are tried: first those of the other kind, then the rest, and the one that
// was silent last. One host with several ports counts once: the port says nothing about whose sound it carries.
func nextRelays(rd *relayData, silent *relayEndpoint) []*relayEndpoint {
	if silent == nil {
		return nil
	}
	var other, same []*relayEndpoint
	for _, ep := range usableRelays(rd) {
		known := sameRelay(ep, silent)
		for _, had := range append(append([]*relayEndpoint{}, other...), same...) {
			known = known || sameRelay(ep, had)
		}
		switch {
		case known:
		case ep.isFNA != silent.isFNA:
			other = append(other, ep)
		default:
			same = append(same, ep)
		}
	}
	if len(other)+len(same) == 0 {
		return nil
	}
	return append(append(other, same...), silent)
}

// relayKind remembers which kind of relay was heard, for each direction of a call.
type relayKind struct{ known, fna bool }

func (e *engine) heardThrough(inbound bool, ep *relayEndpoint) {
	if ep == nil {
		return
	}
	e.mu.Lock()
	defer e.mu.Unlock()
	if e.relayKinds == nil {
		e.relayKinds = map[bool]relayKind{}
	}
	e.relayKinds[inbound] = relayKind{known: true, fna: ep.isFNA}
}

// likelyRelaysFirst puts the kind that was heard in an earlier call first.
func (e *engine) likelyRelaysFirst(rd *relayData, inbound bool, usual []*relayEndpoint) []*relayEndpoint {
	e.mu.Lock()
	kind := e.relayKinds[inbound]
	e.mu.Unlock()
	if !kind.known || len(usual) == 0 || usual[0].isFNA == kind.fna {
		return usual
	}
	var out []*relayEndpoint
	for _, ep := range usableRelays(rd) {
		if ep.isFNA == kind.fna && len(out) < 2 {
			out = append(out, ep)
		}
	}
	return append(out, usual...)
}

func logRelays(log zerolog.Logger, rd *relayData) {
	for _, ep := range usableRelays(rd) {
		log.Info().Str("relay_name", ep.relayName).Bool("fna", ep.isFNA).Uint32("auth_token", ep.authTokenID).
			Uint16("port", ep.addresses[0].port).Msg("relay offered")
	}
}

// searchRelay goes through the relays until heard says so. move connects to one and hands the call over to it.
func searchRelay(ctx context.Context, wait time.Duration, relays []*relayEndpoint, heard func() bool, move func(*relayEndpoint) error, log zerolog.Logger) {
	quiet := func() bool {
		t := time.NewTimer(wait)
		defer t.Stop()
		select {
		case <-ctx.Done():
			return false
		case <-t.C:
			return !heard()
		}
	}
	for round := 0; round < relaySearchRounds; round++ {
		for _, ep := range relays {
			if !quiet() {
				return
			}
			log.Info().Str("relay_name", ep.relayName).Bool("fna", ep.isFNA).Msg("nothing was heard: trying another relay")
			if err := move(ep); err != nil && ctx.Err() == nil {
				log.Warn().Err(err).Str("relay_name", ep.relayName).Msg("the call could not go on through that relay")
			}
		}
	}
}

// isCrossRegionRelay: the endpoint signs with xtoken_id (see relayTokenID).
func isCrossRegionRelay(te2 *waBinary.Node) bool {
	ag := te2.AttrGetter()
	if _, err := strconv.ParseUint(ag.OptionalString("token_id"), 10, 32); err == nil {
		return false
	}
	_, err := strconv.ParseUint(ag.OptionalString("xtoken_id"), 10, 32)
	return err == nil
}

// saidLatency reads how far a relay is from the other side; for a relay of another region it is called xlatency.
func saidLatency(te *waBinary.Node) (ms uint32, crossRegion bool) {
	ag := te.AttrGetter()
	if x := ag.OptionalString("xlatency"); x != "" && ag.OptionalString("latency") == "" {
		return decodeLatency(x), true
	}
	return decodeLatency(ag.OptionalString("latency")), false
}

// what is said of a relay when the offer does not tell how far it is
const usualRelayRTT = 40

// firstRelay is the one that the media of a direct call joins first.
func (e *engine) firstRelay(rd *relayData, inbound bool) *relayEndpoint {
	if l := e.likelyRelaysFirst(rd, inbound, mediaRelayCandidates(rd, inbound, false)); len(l) > 0 {
		return l[0]
	}
	return nil
}

// tellOwnRelay answers what the caller says of its relays with the one that this side joins, once.
func (e *engine) tellOwnRelay(callID string, m *engineCall, theirs *waBinary.Node) {
	for _, te := range theirs.GetChildren() {
		if te.Tag == "te" {
			ms, cross := saidLatency(&te)
			e.c.log.Info().Str("call_id", callID).Str("relay_name", te.AttrGetter().OptionalString("relay_name")).
				Uint32("latency_ms", ms).Bool("cross_region", cross).Msg("the caller names a relay")
		}
	}
	e.mu.Lock()
	if e.calls[callID] != m || m.ownRelaySaid || m.relay == nil {
		e.mu.Unlock()
		return
	}
	m.ownRelaySaid = true
	rd := m.relay
	e.mu.Unlock()
	if ep := e.firstRelay(rd, true); ep == nil || !e.sayOwnRelay(callID, m, ep) {
		// the caller asks again
		e.mu.Lock()
		m.ownRelaySaid = false
		e.mu.Unlock()
	}
}

func (e *engine) sayOwnRelay(callID string, m *engineCall, ep *relayEndpoint) bool {
	ip := net.ParseIP(ep.addresses[0].ipv4).To4()
	e.mu.Lock()
	current := e.calls[callID] == m && !m.group
	to, creator := m.from, m.creator
	e.mu.Unlock()
	if ip == nil || !current {
		return false
	}
	latency := ep.rttMs
	if latency == 0 {
		latency = usualRelayRTT
	}
	node := signaling.BuildRelayLatency(&signaling.RelayLatencyParams{
		CallID: callID, To: to, CallCreator: creator, LatencyMs: latency, RelayName: ep.relayName, CrossRegion: ep.crossRegion,
		AddressBytes: binary.BigEndian.AppendUint16(append([]byte{}, ip...), ep.addresses[0].port),
	})
	node.Attrs["id"] = e.nextCallNodeID()
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	if err := e.transmitCallNode(ctx, node); err != nil {
		e.c.log.Warn().Err(err).Str("call_id", callID).Msg("the caller could not be told of this side's relay")
		return false
	}
	e.c.log.Info().Str("call_id", callID).Str("relay_name", ep.relayName).Bool("fna", ep.isFNA).Uint32("latency_ms", latency).
		Msg("the caller was told which relay this side joins")
	return true
}

// endedElsewhere: an offer that only says that its call is over (answered on the phone, for one) stops the ringing here.
func (e *engine) endedElsewhere(ev *events.CallOffer) bool {
	if ev.Data == nil {
		return false
	}
	ag := ev.Data.AttrGetter()
	reason := ag.OptionalString("terminate_reason")
	if reason == "" {
		if ag.OptionalString("is_call_ended") != "1" {
			return false
		}
		reason = "ended"
	}
	e.mu.Lock()
	m := e.calls[ev.CallID]
	rings := m != nil && m.call != nil && m.direction == CallDirectionIncoming && !m.group && !m.acceptPending &&
		m.call.State() == CallPhaseRinging && directLifecycleMatches(m.from, m.creator, ev.BasicCallMeta)
	e.mu.Unlock()
	if !rings {
		return false
	}
	e.c.log.Info().Str("call_id", ev.CallID).Str("reason", reason).Msg("the call ended elsewhere")
	e.finishCall(ev.CallID, reason)
	return true
}
