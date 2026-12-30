package meowcaller

import (
	"context"
	"crypto/rand"
	"sync"
	"time"

	"github.com/purpshell/meowcaller/relay"
	"github.com/purpshell/meowcaller/stun"
	"github.com/rs/zerolog"
)

// HomeSuite: the phone of the other side measures the relays shortly after the call was taken and moves its sound and
// pictures to the nearest one. Until 0.12.7 this side listened at one relay only, and stopped looking for another with
// the first packet it heard: the call stood as connected, and was silent. So a direct call is at every relay of its
// offer: what is sent goes to all of them, and what comes is taken from whichever brings it, each packet once
// (after https://github.com/purpshell/meowcaller/pull/26, which was tried with Android phones, iPhones and WhatsApp Web).

const (
	// how long it may take to connect to one
	relaySideDial = 6 * time.Second
	// a relay that cannot be reached, or is lost, is tried again so often
	relaySideTries = 4
	relaySideWait  = 3 * time.Second
	// packets of all relays that wait to be read; a full one loses the newest
	relayInboxSize = 512
)

// relaySide is a further relay that a direct call is at.
type relaySide struct {
	ch       relayChannel
	endpoint *relayEndpoint
}

// send leaves a packet out rather than wait: the relay that counts may be another one.
func (s *relaySide) send(packet []byte, limit uint64) {
	if queued := s.ch.BufferedAmount(); queued < limit && uint64(len(packet)) <= limit-queued {
		_, _ = s.ch.Send(packet)
	}
}

type relaySides struct {
	mu     sync.RWMutex
	all    []*relaySide
	closed bool
}

func (s *relaySides) add(one *relaySide) bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.closed {
		return false
	}
	s.all = append(s.all, one)
	return true
}

func (s *relaySides) drop(one *relaySide) {
	s.mu.Lock()
	defer s.mu.Unlock()
	// a new list: send goes through the old one without the lock
	var left []*relaySide
	for _, there := range s.all {
		if there != one {
			left = append(left, there)
		}
	}
	s.all = left
}

func (s *relaySides) send(packet []byte, limit uint64) {
	s.mu.RLock()
	all := s.all
	s.mu.RUnlock()
	for _, one := range all {
		one.send(packet, limit)
	}
}

func (s *relaySides) close() {
	s.mu.Lock()
	all := s.all
	s.all, s.closed = nil, true
	s.mu.Unlock()
	for _, one := range all {
		_ = abortRelayChannel(one.ch)
	}
}

// relayPacket is one message of a relay, on its way to the media loop.
type relayPacket struct {
	data       []byte
	generation uint64
	from       *relayEndpoint
	err        error
}

// readRelay hands the messages of the first relay to the media loop, and the error that ends it.
func readRelay(ctx context.Context, link *relayLink, inbox chan<- relayPacket) {
	buf := make([]byte, relayMessageBufferSize)
	for {
		n, generation, err := link.recvGeneration(buf)
		p := relayPacket{generation: generation, from: link.Endpoint(), err: err}
		if err == nil {
			p.data = append([]byte(nil), buf[:max(0, min(n, len(buf)))]...)
		}
		select {
		case inbox <- p:
		case <-ctx.Done():
			return
		}
		if err != nil {
			return
		}
	}
}

// joinRelaySide keeps a call at one more relay until the call ends or is one of a group.
func joinRelaySide(ctx context.Context, link *relayLink, ep *relayEndpoint, key []byte, inbox chan<- relayPacket,
	dial func(context.Context) (relayChannel, []byte, [][]byte, error), wait, every time.Duration, log zerolog.Logger,
) {
	for try := 1; try <= relaySideTries; try++ {
		if try > 1 {
			select {
			case <-ctx.Done():
				return
			case <-time.After(wait):
			}
		}
		ch, allocation, first, err := dial(ctx)
		if ctx.Err() != nil {
			if err == nil {
				_ = abortRelayChannel(ch)
			}
			return
		}
		if err != nil {
			log.Warn().Err(err).Int("try", try).Str("relay_name", ep.relayName).Msg("the call could not be at that relay too")
			continue
		}
		side := &relaySide{ch: ch, endpoint: ep}
		if !link.sides.add(side) {
			_ = abortRelayChannel(ch)
			return
		}
		log.Info().Str("relay_name", ep.relayName).Bool("fna", ep.isFNA).Msg("the call is at this relay too")
		err = side.run(ctx, link, key, allocation, first, inbox, every)
		link.sides.drop(side)
		_ = abortRelayChannel(ch)
		if ctx.Err() != nil {
			return
		}
		log.Warn().Err(err).Str("relay_name", ep.relayName).Msg("a further relay was lost")
	}
}

func (s *relaySide) run(ctx context.Context, link *relayLink, key, allocation []byte, first [][]byte, inbox chan<- relayPacket, every time.Duration) error {
	ctx, stop := context.WithCancel(ctx)
	defer stop()
	go func() {
		t := time.NewTicker(every)
		defer t.Stop()
		for {
			select {
			case <-ctx.Done():
				// a reader that waits gets its error
				_ = abortRelayChannel(s.ch)
				return
			case <-t.C:
			}
			// the allocation holds the token of this relay: it goes to no other
			s.send(allocation, relayControlQueueLimit)
			var tx [12]byte
			if _, err := rand.Read(tx[:]); err == nil {
				ping := stun.BuildWhatsappPing(tx)
				s.send(ping[:], relayControlQueueLimit)
			}
		}
	}()
	take := func(packet []byte) {
		switch relay.ClassifyRelayPacket(packet) {
		case relay.RelayPacketStun:
			if mt, ok := stun.StunMessageType(packet); ok && mt == stun.MsgBindingRequest {
				if answer, ok := buildRelayBindingSuccess(packet, key); ok {
					s.send(answer, relayControlQueueLimit)
				}
			}
		case relay.RelayPacketRtp, relay.RelayPacketRtcp:
			select {
			case inbox <- relayPacket{data: append([]byte(nil), packet...), generation: link.generation(), from: s.endpoint}:
			case <-ctx.Done():
			default:
			}
		}
	}
	for _, packet := range first {
		take(packet)
	}
	buf := make([]byte, relayMessageBufferSize)
	for {
		n, err := s.ch.Recv(buf)
		if err != nil {
			return err
		}
		if n > 0 && n <= len(buf) {
			take(buf[:n])
		}
	}
}

// seenPackets leaves out what another relay brought already: the same packet twice sets the playing back.
// The time in the packet counts too: a phone that begins its sound anew (its camera goes on) counts from the start again,
// and those packets are new ones.
type seenPackets map[uint32]*[1024]uint64

func (s seenPackets) again(ssrc uint32, seq uint16, timestamp uint32) bool {
	ring := s[ssrc]
	if ring == nil {
		if len(s) >= 64 {
			clear(s)
		}
		ring = new([1024]uint64)
		s[ssrc] = ring
	}
	slot := &ring[int(seq)%len(ring)]
	// one more than the number, for zero to mean none
	mark := (uint64(seq)+1)<<32 | uint64(timestamp)
	if *slot == mark {
		return true
	}
	*slot = mark
	return false
}

// relaysHeard notes through which relay the other side comes, and each time that this changes.
type relaysHeard struct {
	at   *relayEndpoint
	said int
}

func (h *relaysHeard) through(ep *relayEndpoint) (changed bool) {
	if ep == nil || h.at == ep || sameRelay(h.at, ep) {
		return false
	}
	h.at = ep
	h.said++
	return true
}
