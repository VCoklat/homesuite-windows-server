package hscalls

import (
	"context"
	"errors"
	"fmt"
	"net"
	"strings"
	"sync"
	"time"

	"github.com/pion/ice/v4"
	"github.com/pion/interceptor"
	"github.com/pion/rtcp"
	"github.com/pion/rtp"
	"github.com/pion/webrtc/v4"
	"github.com/rs/zerolog"
)

// Words need little: with 60 ms in a packet, a minute is about 200 KB each way.
const bitrate = 20000

const opusSettings = "minptime=10;useinbandfec=1;usedtx=1;stereo=0;maxaveragebitrate=20000"

// Rooms for the page's sound. All of it goes through one UDP port of this PC, or, where UDP does not get through, one
// TCP port with the same number: HomeSuite's launcher passes both on from ports that the firewall knows.
type studio struct {
	api *webrtc.API
	udp *net.UDPConn
	log zerolog.Logger
}

// doors are how the page reaches this PC from where it is.
type doors struct {
	// addresses of this PC, the one that the page used first
	ways []string
	// the port for UDP, and the one for TCP (0: none)
	udp, tcp int
}

func newStudio(log zerolog.Logger, port int) (*studio, error) {
	udp, err := net.ListenUDP("udp4", &net.UDPAddr{IP: net.IPv4(127, 0, 0, 1), Port: port})
	if err != nil {
		return nil, err
	}
	tcp, err := net.Listen("tcp4", udp.LocalAddr().String())
	if err != nil {
		return nil, errors.Join(err, udp.Close())
	}
	codecs := &webrtc.MediaEngine{}
	err = codecs.RegisterCodec(webrtc.RTPCodecParameters{
		RTPCodecCapability: webrtc.RTPCodecCapability{
			MimeType: webrtc.MimeTypeOpus, ClockRate: 48000, Channels: 2, SDPFmtpLine: opusSettings,
			RTCPFeedback: []webrtc.RTCPFeedback{{Type: "nack"}},
		},
		PayloadType: 111,
	}, webrtc.RTPCodecTypeAudio)
	if err != nil {
		return nil, errors.Join(err, udp.Close(), tcp.Close())
	}
	err = codecs.RegisterCodec(webrtc.RTPCodecParameters{RTPCodecCapability: webrtc.RTPCodecCapability{
		MimeType: h264.MimeType, ClockRate: h264.ClockRate, SDPFmtpLine: h264.SDPFmtpLine,
		RTCPFeedback: []webrtc.RTCPFeedback{{Type: "ccm", Parameter: "fir"}, {Type: "nack"}, {Type: "nack", Parameter: "pli"}},
	}, PayloadType: 102}, webrtc.RTPCodecTypeVideo)
	if err != nil {
		return nil, errors.Join(err, udp.Close(), tcp.Close())
	}
	// browsers on some phones only have the plain baseline
	err = codecs.RegisterCodec(webrtc.RTPCodecParameters{RTPCodecCapability: webrtc.RTPCodecCapability{
		MimeType: h264.MimeType, ClockRate: h264.ClockRate, SDPFmtpLine: strings.Replace(h264.SDPFmtpLine, "42e01f", "42001f", 1),
		RTCPFeedback: []webrtc.RTCPFeedback{{Type: "ccm", Parameter: "fir"}, {Type: "nack"}, {Type: "nack", Parameter: "pli"}},
	}, PayloadType: 104}, webrtc.RTPCodecTypeVideo)
	if err != nil {
		return nil, errors.Join(err, udp.Close(), tcp.Close())
	}
	helpers := &interceptor.Registry{}
	if err = errors.Join(webrtc.ConfigureNack(codecs, helpers), webrtc.ConfigureRTCPReports(helpers)); err != nil {
		return nil, errors.Join(err, udp.Close(), tcp.Close())
	}
	settings := webrtc.SettingEngine{}
	settings.SetLite(true) // the page looks for the way, this side only answers
	settings.SetNetworkTypes([]webrtc.NetworkType{webrtc.NetworkTypeUDP4, webrtc.NetworkTypeTCP4})
	settings.SetIncludeLoopbackCandidate(true)
	settings.SetICEUDPMux(webrtc.NewICEUDPMux(nil, udp))
	// what cannot go out at once waits here, and does not hold the call up
	settings.SetICETCPMux(ice.NewTCPMuxDefault(ice.TCPMuxParams{
		Listener: tcp, ReadBufferSize: 32, WriteBufferSize: 64 << 10, FirstStunBindTimeout: 10 * time.Second,
	}))
	settings.DisableActiveTCP(true)
	settings.SetICETimeouts(8*time.Second, 25*time.Second, 2*time.Second)
	return &studio{
		api: webrtc.NewAPI(webrtc.WithMediaEngine(codecs), webrtc.WithInterceptorRegistry(helpers), webrtc.WithSettingEngine(settings)),
		udp: udp,
		log: log,
	}, nil
}

// media is the page's end of a call's sound. The page may connect again (another network): the call does not notice.
type media struct {
	studio *studio
	in     *inbound
	out    *outbound
	// the others' pictures, and what becomes of the page's own
	gallery *gallery
	show    func(unit []byte, lasts time.Duration)

	mu     sync.Mutex
	pc     *webrtc.PeerConnection
	eye    webrtc.SSRC // the page's camera
	asked  time.Time
	closed bool
	onLink func(up bool)
}

func (s *studio) newMedia(onLink func(up bool)) (*media, error) {
	in, err := newInbound()
	if err != nil {
		return nil, err
	}
	out, err := newOutbound()
	if err != nil {
		return nil, err
	}
	return &media{studio: s, in: in, out: out, gallery: &gallery{log: s.log}, onLink: onLink}, nil
}

// connect takes the page's offer and answers it.
func (m *media) connect(ctx context.Context, offer string, to doors) (string, error) {
	pc, err := m.studio.api.NewPeerConnection(webrtc.Configuration{})
	if err != nil {
		return "", err
	}
	track, err := webrtc.NewTrackLocalStaticRTP(webrtc.RTPCodecCapability{
		MimeType: webrtc.MimeTypeOpus, ClockRate: 48000, Channels: 2, SDPFmtpLine: opusSettings,
	}, "suara", "homesuite")
	if err != nil {
		return "", errors.Join(err, pc.Close())
	}
	sender, err := pc.AddTrack(track)
	if err != nil {
		return "", errors.Join(err, pc.Close())
	}
	go func() {
		buf := make([]byte, 1500)
		for {
			if _, _, err := sender.Read(buf); err != nil {
				return
			}
		}
	}()
	// as many pictures as the page has room for: a page from before there were any asks for none
	var pictures []*webrtc.TrackLocalStaticSample
	for i := range min(strings.Count(offer, "m=video "), slots) {
		picture, err := webrtc.NewTrackLocalStaticSample(h264, fmt.Sprintf("gambar%d", i+1), fmt.Sprintf("orang%d", i+1))
		if err != nil {
			return "", errors.Join(err, pc.Close())
		}
		sender, err := pc.AddTrack(picture)
		if err != nil {
			return "", errors.Join(err, pc.Close())
		}
		pictures = append(pictures, picture)
		go m.gallery.answers(sender, i)
	}
	pc.OnTrack(func(track *webrtc.TrackRemote, _ *webrtc.RTPReceiver) {
		if track.Kind() == webrtc.RTPCodecTypeVideo {
			m.watch(pc, track)
			return
		}
		if track.Kind() != webrtc.RTPCodecTypeAudio {
			return
		}
		if m.isNow(pc) {
			m.in.restart()
		}
		for {
			packet, _, err := track.ReadRTP()
			if err != nil {
				return
			}
			if m.isNow(pc) {
				m.in.push(packet)
			}
		}
	})
	pc.OnConnectionStateChange(func(state webrtc.PeerConnectionState) {
		m.studio.log.Debug().Stringer("state", state).Msg("Sound of the page")
		if !m.isNow(pc) {
			return
		}
		switch state {
		case webrtc.PeerConnectionStateConnected:
			m.out.to(func(packet *rtp.Packet) { _ = track.WriteRTP(packet) })
			m.gallery.to(pictures)
			m.onLink(true)
		case webrtc.PeerConnectionStateDisconnected, webrtc.PeerConnectionStateFailed, webrtc.PeerConnectionStateClosed:
			m.onLink(false)
		default:
		}
	})
	m.mu.Lock()
	if m.closed {
		m.mu.Unlock()
		return "", errors.Join(errors.New("the call is over"), pc.Close())
	}
	before := m.pc
	m.pc = pc
	m.eye = 0
	m.mu.Unlock()
	if before != nil {
		m.out.to(nil)
		go func() { _ = before.Close() }()
	}

	if err = pc.SetRemoteDescription(webrtc.SessionDescription{Type: webrtc.SDPTypeOffer, SDP: offer}); err != nil {
		return "", err
	}
	answer, err := pc.CreateAnswer(nil)
	if err != nil {
		return "", err
	}
	gathered := webrtc.GatheringCompletePromise(pc)
	if err = pc.SetLocalDescription(answer); err != nil {
		return "", err
	}
	select {
	case <-gathered:
	case <-ctx.Done():
		return "", ctx.Err()
	}
	return toPage(pc.LocalDescription().SDP, to), nil
}

// watch passes the page's camera on.
func (m *media) watch(pc *webrtc.PeerConnection, track *webrtc.TrackRemote) {
	m.mu.Lock()
	m.eye = track.SSRC()
	m.mu.Unlock()
	build := newCamera()
	for {
		packet, _, err := track.ReadRTP()
		if err != nil {
			return
		}
		if !m.isNow(pc) || len(packet.Payload) == 0 {
			continue
		}
		frames, lost := build.push(packet)
		if lost {
			m.whole()
		}
		for _, frame := range frames {
			m.show(frame.Data, frame.Duration)
		}
	}
}

// whole asks the page for a frame that needs no earlier ones.
func (m *media) whole() {
	m.mu.Lock()
	pc, eye := m.pc, m.eye
	soon := time.Since(m.asked) < 500*time.Millisecond
	if !soon {
		m.asked = time.Now()
	}
	m.mu.Unlock()
	if pc != nil && eye != 0 && !soon {
		_ = pc.WriteRTCP([]rtcp.Packet{&rtcp.PictureLossIndication{MediaSSRC: uint32(eye)}})
	}
}

func (m *media) isNow(pc *webrtc.PeerConnection) bool {
	m.mu.Lock()
	defer m.mu.Unlock()
	return m.pc == pc && !m.closed
}

func (m *media) close() {
	m.mu.Lock()
	pc := m.pc
	m.pc = nil
	m.closed = true
	m.mu.Unlock()
	m.out.to(nil)
	m.gallery.to(nil)
	if pc != nil {
		_ = pc.Close()
	}
}

// toPage names the addresses that lead to this PC in place of the one behind the launcher, and asks for 60 ms in each
// packet (a third of the packets, and the phone's radio sleeps between them), few bits and nothing for silence.
func toPage(sdp string, to doors) string {
	var out strings.Builder
	named := false
	for line := range strings.Lines(sdp) {
		line = strings.TrimRight(line, "\r\n")
		switch {
		case line == "":
			continue
		case strings.HasPrefix(line, "a=candidate:"):
			if named {
				continue
			}
			named = true
			for i, way := range to.ways {
				fmt.Fprintf(&out, "a=candidate:%d 1 udp %d %s %d typ host generation 0\r\n", i+1, 2130706431-i*256, way, to.udp)
			}
			for i, way := range to.ways {
				if to.tcp != 0 {
					fmt.Fprintf(&out, "a=candidate:%d 1 tcp %d %s %d typ host tcptype passive generation 0\r\n", i+101, 1518280447-i*256, way, to.tcp)
				}
			}
			continue
		case strings.HasPrefix(line, "a=ptime:"), strings.HasPrefix(line, "a=maxptime:"):
			continue
		case strings.HasPrefix(line, "a=fmtp:111 "):
			// pion repeats the page's own settings: without ours it would send 32 kbit/s, silence included
			line = "a=fmtp:111 " + opusSettings
		}
		out.WriteString(line)
		out.WriteString("\r\n")
		if strings.HasPrefix(line, "a=rtpmap:111 ") {
			out.WriteString("a=ptime:60\r\na=maxptime:60\r\n")
		}
	}
	return out.String()
}
