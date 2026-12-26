package hscalls

import (
	"math"
	"sync"
	"time"

	"github.com/pion/rtp"
	"github.com/purpshell/meowcaller"
	"github.com/thesyncim/gopus"
)

const (
	rate  = meowcaller.SampleRate   // 16 kHz
	frame = meowcaller.FrameSamples // 60 ms
	// WebRTC counts Opus in 48 kHz, whatever is in it
	clock = 48000 / rate

	// what waits before it is played: little on a good network, more after it ran dry in the middle of a word
	waitLeast = frame
	waitStep  = rate * 20 / 1000
	waitMost  = rate * 260 / 1000
	// more than this on top came late all at once: it is caught up
	waitSpare = rate * 200 / 1000
	// so long without running dry, and a little less waits
	calm = 20 * time.Second
	// a packet is given up when this many later ones are there
	missing = 2
)

// inbound turns the page's packets into frames for the call. The browser sends nothing while nobody speaks.
type inbound struct {
	mu      sync.Mutex
	dec     *gopus.Decoder
	pcm     []float32
	waiting map[uint16]*rtp.Packet
	next    uint16
	started bool
	nextTS  uint32
	playing bool
	dry     bool
	want    int
	since   time.Time
	level   float32
	out     []float32
}

func newInbound() (*inbound, error) {
	dec, err := gopus.NewDecoder(gopus.DefaultDecoderConfig(rate, 1))
	if err != nil {
		return nil, err
	}
	return &inbound{dec: dec, waiting: map[uint16]*rtp.Packet{}, want: waitLeast, out: make([]float32, 6*frame)}, nil
}

// restart is for a new connection of the same page: its numbers begin anew.
func (in *inbound) restart() {
	in.mu.Lock()
	defer in.mu.Unlock()
	in.started = false
	clear(in.waiting)
}

func (in *inbound) push(p *rtp.Packet) {
	in.mu.Lock()
	defer in.mu.Unlock()
	if len(p.Payload) == 0 {
		return
	}
	if !in.started {
		in.started = true
		in.next = p.SequenceNumber
		in.nextTS = p.Timestamp
	}
	if ahead := int16(p.SequenceNumber - in.next); ahead < 0 {
		return // too late, or twice
	} else if ahead > 200 {
		clear(in.waiting)
		in.next = p.SequenceNumber
	}
	in.waiting[p.SequenceNumber] = p
	for len(in.waiting) > 0 {
		now, ok := in.waiting[in.next]
		if !ok {
			if len(in.waiting) < missing {
				return
			}
			// the packet after a lost one may hold a rough copy of it
			n := frame
			if after, ok := in.waiting[in.next+1]; ok {
				if d := int32(after.Timestamp-in.nextTS) / clock; d > 0 && d <= 2*frame {
					n = int(d)
				}
				in.decode(after.Payload, n, true)
			} else {
				in.decode(nil, n, false)
			}
			in.nextTS += uint32(n * clock)
			in.next++
			continue
		}
		delete(in.waiting, in.next)
		in.next++
		if in.dry && now.Timestamp == in.nextTS {
			// no silence between them, and still nothing was left to play: this one was late
			in.want = min(in.want+waitStep, waitMost)
			in.since = time.Now()
		}
		in.dry = false
		n := in.decode(now.Payload, 0, false)
		in.nextTS = now.Timestamp + uint32(n*clock)
	}
}

func (in *inbound) decode(payload []byte, samples int, fec bool) int {
	out := in.out
	if samples > 0 {
		out = out[:min(samples, len(out))]
	}
	var n int
	var err error
	if fec {
		n, err = in.dec.DecodeWithFEC(payload, out, true)
	} else {
		n, err = in.dec.Decode(payload, out)
	}
	if err != nil {
		if samples == 0 {
			return frame
		}
		clear(out)
		n = len(out)
	}
	in.pcm = append(in.pcm, out[:n]...)
	if over := len(in.pcm) - in.want - waitSpare - frame; over > 0 {
		in.pcm = in.pcm[over:]
	}
	return n
}

// ReadFrame gives the call its next 60 ms.
func (in *inbound) ReadFrame() ([]float32, error) {
	in.mu.Lock()
	defer in.mu.Unlock()
	out := make([]float32, frame)
	if !in.playing && len(in.pcm) >= max(in.want, frame) {
		in.playing = true
	}
	if in.playing {
		n := copy(out, in.pcm)
		in.pcm = in.pcm[n:]
		if len(in.pcm) == 0 {
			in.pcm = nil
		}
		if n < frame {
			in.playing = false
			in.dry = true
		}
		if in.want > waitLeast && time.Since(in.since) > calm {
			in.want -= waitStep
			in.since = time.Now()
		}
	}
	in.level = loudness(out)
	return out, nil
}

// Close is for the library: the page's side goes on.
func (in *inbound) Close() error { return nil }

func loudness(pcm []float32) float32 {
	var sum float64
	for _, v := range pcm {
		sum += float64(v) * float64(v)
	}
	return float32(math.Sqrt(sum / float64(max(len(pcm), 1))))
}

// outbound turns what the other person says into packets for the page: one per 60 ms, none while they are silent.
type outbound struct {
	mu     sync.Mutex
	enc    *gopus.Encoder
	pcm    []float32
	packet []byte
	seq    uint16
	ts     uint32
	quiet  bool
	last   time.Time
	send   func(*rtp.Packet)
	// for the log: what came from the other person, how loud it was at most, and what went to the page
	came, sent int
	loudest    float32
}

func newOutbound() (*outbound, error) {
	enc, err := gopus.NewEncoder(gopus.EncoderConfig{SampleRate: rate, Channels: 1, Application: gopus.ApplicationVoIP})
	if err != nil {
		return nil, err
	}
	if err = enc.SetFrameSize(frame); err != nil {
		return nil, err
	}
	if err = enc.SetBitrate(bitrate); err != nil {
		return nil, err
	}
	enc.SetDTX(true)
	enc.SetFEC(true)
	_ = enc.SetPacketLoss(5)
	return &outbound{enc: enc, packet: make([]byte, 1275), seq: 1, quiet: true}, nil
}

// to sends the packets to a page from now on; nil to nobody.
func (o *outbound) to(send func(*rtp.Packet)) {
	o.mu.Lock()
	o.send = send
	o.quiet = true
	o.mu.Unlock()
}

// WriteFrame takes what the other person said.
func (o *outbound) WriteFrame(pcm []float32) error {
	o.mu.Lock()
	defer o.mu.Unlock()
	now := time.Now()
	if gap := now.Sub(o.last); !o.last.IsZero() && gap > 500*time.Millisecond && len(o.pcm) == 0 {
		// nothing came for a while: the clock went on
		o.ts += uint32(gap/(60*time.Millisecond)) * frame * clock
		o.quiet = true
	}
	o.last = now
	o.came++
	o.loudest = max(o.loudest, loudness(pcm))
	o.pcm = append(o.pcm, pcm...)
	for len(o.pcm) >= frame {
		n, err := o.enc.Encode(o.pcm[:frame], o.packet)
		o.pcm = o.pcm[frame:]
		ts := o.ts
		o.ts += frame * clock
		if err != nil || n <= 2 {
			// 0 to 2 bytes: silence that need not be sent
			o.quiet = true
			continue
		}
		if o.send != nil {
			o.send(&rtp.Packet{
				Header:  rtp.Header{Version: 2, Marker: o.quiet, SequenceNumber: o.seq, Timestamp: ts},
				Payload: append([]byte(nil), o.packet[:n]...),
			})
			o.seq++
			o.sent++
		}
		o.quiet = false
	}
	if len(o.pcm) == 0 {
		o.pcm = nil
	}
	return nil
}

// told is for the log, when the call is over.
func (o *outbound) told() (came, sent int, loudest float32) {
	o.mu.Lock()
	defer o.mu.Unlock()
	return o.came, o.sent, o.loudest
}

// Close is for the library: the page's side goes on.
func (o *outbound) Close() error { return nil }
