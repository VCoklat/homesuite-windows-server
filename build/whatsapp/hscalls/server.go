package hscalls

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"errors"
	"net"
	"net/http"
	"net/netip"
	"os"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/coder/websocket"
	"github.com/coder/websocket/wsjson"
	"github.com/purpshell/meowcaller"
	"github.com/rs/zerolog"
)

const (
	// a call goes on for so long after its page went away: a phone changes its network, a page is opened anew
	alone = 20 * time.Second
	// so long after it is over the page can still ask why
	remembered = 2 * time.Minute
	// nobody answers for so long
	patience = 60 * time.Second
	// a call without the page's sound for so long is no call
	silent = 25 * time.Second
	// a call that was taken, and in which nothing at all comes from WhatsApp for so long, is no call either
	mute = 40 * time.Second
	// the page may ask for a call that comes in so long before it is here
	early = 4 * time.Second
)

// Server is what the chat page talks to, through HomeSuite's launcher, which lets only the signed-in page in.
type Server struct {
	log    zerolog.Logger
	studio *studio
	port   int

	mu    sync.Mutex
	lines map[string]Line
	calls map[string]*session
}

var (
	theServer *Server
	once      sync.Once
)

// Get starts the server when it is first asked for. It is nil when calls are off.
func Get(log zerolog.Logger) *Server {
	once.Do(func() {
		address := os.Getenv("HOMESUITE_CALLS")
		if address == "" {
			return
		}
		log = log.With().Str("component", "calls").Logger()
		server, err := start(log, address, os.Getenv("HOMESUITE_CALLS_SOUND"))
		if err != nil {
			log.Err(err).Msg("Calls are off")
			return
		}
		theServer = server
	})
	return theServer
}

func start(log zerolog.Logger, address, sound string) (*Server, error) {
	inner, err := strconv.Atoi(sound)
	if err != nil {
		return nil, errors.New("HOMESUITE_CALLS_SOUND is not a port")
	}
	listener, err := net.Listen("tcp4", address)
	if err != nil {
		return nil, err
	}
	studio, err := newStudio(log, inner)
	if err != nil {
		return nil, errors.Join(err, listener.Close())
	}
	s := &Server{
		log: log, studio: studio, port: listener.Addr().(*net.TCPAddr).Port,
		lines: map[string]Line{}, calls: map[string]*session{},
	}
	mux := http.NewServeMux()
	mux.HandleFunc("GET /hs-call/check", s.check)
	mux.HandleFunc("GET /hs-call/ws", s.page)
	mux.HandleFunc("GET /hs-call/people", s.people)
	if user := os.Getenv("HOMESUITE_CALLS_ECHO"); user != "" {
		// a line to nobody, for the build's tests
		line := EchoLine{User: user}
		s.Add(line)
		mux.HandleFunc("GET /hs-call/ring-me", func(w http.ResponseWriter, r *http.Request) {
			call := NewEchoCall(newID())
			call.video = r.URL.Query().Has("video")
			s.Ring(line, call)
			answer(w, http.StatusOK, map[string]any{"id": call.ID(), "at": time.Now().UnixMilli()})
		})
	}
	go func() {
		server := &http.Server{Handler: mux, ReadHeaderTimeout: 10 * time.Second}
		log.Err(server.Serve(listener)).Msg("Calls stopped")
	}()
	log.Info().Str("address", address).Msg("Calls are on")
	return s, nil
}

// Add makes a login's line known. The last one of a person counts.
func (s *Server) Add(line Line) {
	s.mu.Lock()
	s.lines[line.Owner()] = line
	s.mu.Unlock()
}

// Remove forgets a line, if it is still the one that counts.
func (s *Server) Remove(line Line) {
	s.mu.Lock()
	if s.lines[line.Owner()] == line {
		delete(s.lines, line.Owner())
	}
	s.mu.Unlock()
}

func (s *Server) line(user string) Line {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.lines[user]
}

func answer(w http.ResponseWriter, status int, body any) {
	w.Header().Set("Content-Type", "application/json")
	w.Header().Set("Cache-Control", "no-store")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(body)
}

// check: can this chat be called?
func (s *Server) check(w http.ResponseWriter, r *http.Request) {
	line := s.line(r.URL.Query().Get("user"))
	group, err := false, ErrNotConnected
	if line != nil {
		group, err = line.Check(r.Context(), r.URL.Query().Get("room"))
	}
	if err != nil {
		answer(w, http.StatusOK, map[string]any{"can": false, "reason": err.Error()})
		return
	}
	answer(w, http.StatusOK, map[string]any{"can": true, "group": group})
}

// people: who can be called, or asked to join?
func (s *Server) people(w http.ResponseWriter, r *http.Request) {
	line := s.line(r.URL.Query().Get("user"))
	if line == nil {
		answer(w, http.StatusConflict, map[string]string{"reason": ErrNotConnected.Error()})
		return
	}
	people, err := line.People(r.Context(), r.URL.Query().Get("room"), r.URL.Query().Has("all"))
	if err != nil {
		answer(w, http.StatusConflict, map[string]string{"reason": err.Error()})
		return
	}
	if people == nil {
		people = []Person{}
	}
	answer(w, http.StatusOK, people)
}

// doorsFor: the launcher knows the addresses of this PC (the one that the page used comes first), and the page's own
// port, which takes sound too.
func (s *Server) doorsFor(r *http.Request) doors {
	to := doors{udp: s.port}
	for part := range strings.SplitSeq(r.Header.Get("X-HomeSuite-Ways"), ",") {
		if addr, err := netip.ParseAddr(strings.TrimSpace(part)); err == nil && addr.Is4() {
			to.ways = append(to.ways, addr.String())
		}
	}
	if len(to.ways) == 0 {
		to.ways = append(to.ways, "127.0.0.1")
	}
	if port, err := strconv.ParseUint(r.Header.Get("X-HomeSuite-Port"), 10, 16); err == nil {
		to.tcp = int(port)
	}
	return to
}

// find waits a moment for a call that comes in: the message about it may be faster.
func (s *Server) find(ctx context.Context, user, id string) *session {
	for end := time.Now().Add(early); ; {
		s.mu.Lock()
		call := s.calls[id]
		s.mu.Unlock()
		if call != nil && call.user == user {
			return call
		} else if call != nil || time.Now().After(end) {
			return nil
		}
		select {
		case <-ctx.Done():
			return nil
		case <-time.After(100 * time.Millisecond):
		}
	}
}

type fromPage struct {
	Type string `json:"t"`
	SDP  string `json:"sdp,omitempty"`
	On   bool   `json:"on,omitempty"`
	Who  string `json:"who,omitempty"`
}

type toThePage struct {
	Type   string `json:"t"`
	ID     string `json:"id,omitempty"`
	State  State  `json:"state,omitempty"`
	Reason string `json:"reason,omitempty"`
	For    int64  `json:"for,omitempty"` // ms since the talking began: clocks differ
	Video  bool   `json:"video,omitempty"`
	SDP    string `json:"sdp,omitempty"`
	// a call with several, and who they are; of one with one person, only whose picture is where
	Group  bool     `json:"group,omitempty"`
	People []Person `json:"people,omitempty"`
	Who    string   `json:"who,omitempty"`
}

// page is one connection of the page, for one call: a new one (room), or one that is there (id).
func (s *Server) page(w http.ResponseWriter, r *http.Request) {
	query := r.URL.Query()
	user, room, id := query.Get("user"), query.Get("room"), query.Get("id")
	var call *session
	if id != "" {
		if call = s.find(r.Context(), user, id); call == nil {
			answer(w, http.StatusNotFound, map[string]string{"reason": "unknown"})
			return
		}
	} else if s.line(user) == nil {
		answer(w, http.StatusConflict, map[string]string{"reason": ErrNotConnected.Error()})
		return
	}
	conn, err := websocket.Accept(w, r, &websocket.AcceptOptions{InsecureSkipVerify: true}) // the launcher looked at who asks
	if err != nil {
		return
	}
	conn.SetReadLimit(64 << 10)
	defer func() { _ = conn.CloseNow() }()
	ctx := r.Context()
	say := make(chan toThePage, 32)
	go func() {
		for {
			select {
			case msg := <-say:
				to, cancel := context.WithTimeout(ctx, 10*time.Second)
				err := wsjson.Write(to, conn, msg)
				cancel()
				if err != nil {
					_ = conn.CloseNow()
					return
				}
			case <-ctx.Done():
				return
			}
		}
	}()
	if call == nil {
		wish := Wish{Video: query.Get("video") != ""}
		if who := query.Get("who"); who != "" {
			wish.Who = strings.Split(who, ",")
		}
		call = s.dial(user, room, wish)
	}
	leave := call.enter(say)
	defer leave()
	to := s.doorsFor(r)
	// offers are answered one after the other, beside the rest: hanging up does not wait for them
	offers := make(chan string, 8)
	defer close(offers)
	go func() {
		for offer := range offers {
			sdp, err := call.media.connect(ctx, offer, to)
			if err != nil {
				s.log.Warn().Err(err).Str("call", call.id).Msg("The page's sound cannot be connected")
				put(say, toThePage{Type: "error", Reason: "sound"})
				continue
			}
			put(say, toThePage{Type: "answer", SDP: sdp})
		}
	}()
	for {
		var msg fromPage
		if err = wsjson.Read(ctx, conn, &msg); err != nil {
			return
		}
		switch msg.Type {
		case "offer":
			select {
			case offers <- msg.SDP:
			default:
				s.log.Warn().Str("call", call.id).Msg("The page offers its sound too often")
			}
		case "accept":
			call.accept(msg.On)
		case "decline":
			call.end("declined", func(c Call) error { return c.Decline() })
		case "hangup":
			call.end("hangup", func(c Call) error { return c.HangUp() })
		case "silent":
			s.log.Warn().Str("call", call.id).Msg("The browser does not play the sound until something is pressed")
		case "seen":
			// what the page itself knows of the sound and the pictures: did the browser play and draw any?
			line := s.log.Info()
			if !msg.On {
				line = s.log.Warn()
			}
			line.Str("call", call.id).Bool("drawn", msg.On).Str("told", msg.Who[:min(len(msg.Who), 700)]).Msg("The other side on the page")
		case "mute":
			call.mute(msg.On)
		case "camera":
			call.turnCamera(msg.On)
		case "invite":
			go call.invite(msg.Who, say)
		}
	}
}

func put(to chan toThePage, msg toThePage) {
	select {
	case to <- msg:
	default: // a page that does not read
	}
}

// session is a call and the page (or pages) that show it.
type session struct {
	server *Server
	id     string
	user   string
	media  *media
	cancel context.CancelFunc

	mu     sync.Mutex
	call   Call
	state  State
	reason string
	wish   string // why this side ends it
	since  time.Time
	video  bool
	pages  map[chan toThePage]struct{}
	left   *time.Timer // nobody shows it
	mutes  *time.Timer // the page has no sound
	up     bool
	muted  bool
	camera bool
	people []Person
}

// waiting: nobody has taken it yet. The caller holds the lock.
func (c *session) waiting() bool { return c.state == Calling || c.state == Ringing }

func newID() string {
	b := make([]byte, 16)
	_, _ = rand.Read(b)
	return "hs-" + hex.EncodeToString(b)
}

func (s *Server) newSession(user, id string, state State) (*session, error) {
	c := &session{server: s, id: id, user: user, state: state, pages: map[chan toThePage]struct{}{}}
	media, err := s.studio.newMedia(c.onLink)
	if err != nil {
		return nil, err
	}
	c.media = media
	media.gallery.changed = c.retell
	media.show = c.show
	s.mu.Lock()
	defer s.mu.Unlock()
	s.calls[id] = c
	return c, nil
}

// dial shows a new call at once and makes it meanwhile.
func (s *Server) dial(user, room string, wish Wish) *session {
	c, err := s.newSession(user, newID(), Calling)
	if err != nil {
		s.log.Err(err).Msg("No sound for a new call")
		c = &session{server: s, id: newID(), user: user, state: Ended, reason: "sound", pages: map[chan toThePage]struct{}{}, media: &media{closed: true}}
		return c
	}
	c.video, c.camera = wish.Video, wish.Video
	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	c.cancel = cancel
	go func() {
		defer cancel()
		line := s.line(user)
		if line == nil {
			c.over(ErrNotConnected.Error())
			return
		}
		call, err := line.Dial(ctx, room, wish)
		if err != nil {
			s.log.Warn().Err(err).Str("call", c.id).Msg("The call cannot be made")
			c.over(err.Error())
			return
		}
		if !c.take(call) {
			_ = call.HangUp()
		}
	}()
	return c
}

// Ring makes an incoming call known. The page learns of it from the message in the chat, and asks for it by its ID.
func (s *Server) Ring(line Line, call Call) bool {
	c, err := s.newSession(line.Owner(), call.ID(), Ringing)
	if err != nil {
		s.log.Err(err).Msg("No sound for an incoming call")
		return false
	}
	c.take(call)
	return true
}

// take is the moment the line has the call.
func (c *session) take(call Call) bool {
	video := call.Video()
	c.mu.Lock()
	if c.state == Ended {
		c.mu.Unlock()
		return false
	}
	c.call = call
	c.video = video
	muted := c.muted
	ours := c.cancel != nil
	c.mu.Unlock()
	call.Sound(c.media.in, c.media.out)
	call.Pictures(c.media.gallery.show, c.media.gallery.gone, c.media.whole)
	call.OnPeople(func(people []Person) {
		c.mu.Lock()
		c.people = people
		c.mu.Unlock()
		c.retell()
	})
	call.OnState(func(state State, reason string) {
		if state == Ended {
			c.over(reason)
		} else {
			c.become(state)
		}
	})
	if muted {
		c.mute(true)
	}
	time.AfterFunc(patience, func() {
		c.mu.Lock()
		waiting := c.waiting()
		c.mu.Unlock()
		if waiting && ours {
			c.end("no-answer", func(call Call) error { return call.HangUp() })
		} else if waiting {
			c.end("no-answer", func(call Call) error { return call.Leave() })
		}
	})
	return true
}

func (c *session) now() toThePage {
	msg := toThePage{Type: "state", ID: c.id, State: c.state, Reason: c.reason, Video: c.video}
	if !c.since.IsZero() {
		msg.For = time.Since(c.since).Milliseconds()
	}
	if c.call != nil && c.media.gallery != nil {
		msg.Group = c.call.Group()
		people := slices.Clone(c.people)
		if !msg.Group {
			people = []Person{{ID: c.call.Peer(), Here: true}}
		}
		for i, p := range people {
			if slot, turn, ok := c.media.gallery.at(p.ID); ok {
				people[i].Slot, people[i].Turn = slot+1, turn
			}
		}
		msg.People = people
	}
	return msg
}

// retell: something changed that is no state of its own.
func (c *session) retell() {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.state != Ended {
		c.tell()
	}
}

// show sends the page's picture on, while the camera is meant to be on.
func (c *session) show(unit []byte, lasts time.Duration) {
	c.mu.Lock()
	call := c.call
	on := c.camera && c.state == Active
	c.mu.Unlock()
	if on && call != nil {
		if err := call.Show(unit, lasts); errors.Is(err, meowcaller.ErrVideoFrameDropped) {
			// what follows builds on it
			c.media.whole()
		}
	}
}

func (c *session) turnCamera(on bool) {
	c.mu.Lock()
	c.camera = on
	call := c.call
	running := c.state == Active
	c.mu.Unlock()
	if call == nil || !running {
		return
	}
	go c.tellCamera(call, on)
}

func (c *session) tellCamera(call Call, on bool) {
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	err := call.Camera(ctx, on)
	if err == nil {
		if on {
			c.media.whole()
		}
		return
	}
	c.server.log.Warn().Err(err).Str("call", c.id).Bool("on", on).Msg("The camera could not be turned")
	if on {
		c.mu.Lock()
		c.camera = false
		for page := range c.pages {
			put(page, toThePage{Type: "error", Reason: "camera"})
		}
		c.mu.Unlock()
	}
}

func (c *session) invite(who string, page chan toThePage) {
	c.mu.Lock()
	call := c.call
	running := c.state == Active
	c.mu.Unlock()
	reason := ""
	if call == nil || !running {
		reason = "not-active"
	} else {
		ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
		defer cancel()
		if err := call.Invite(ctx, who); err != nil {
			c.server.log.Warn().Err(err).Str("call", c.id).Msg("Nobody could be asked to join")
			reason = "failed"
		}
	}
	put(page, toThePage{Type: "invited", Who: who, Reason: reason})
}

func (c *session) tell() {
	msg := c.now()
	for page := range c.pages {
		put(page, msg)
	}
}

func (c *session) become(state State) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.state == Ended || c.state == state || c.state == Active {
		return
	}
	c.state = state
	if state == Connecting && c.call != nil && !c.call.Group() {
		time.AfterFunc(mute, c.unheard)
	}
	if state == Active {
		c.since = time.Now()
		// a call that began with a picture has one already; one that was turned on meanwhile is told of now
		if c.camera != (c.video && c.cancel != nil) || c.camera && c.cancel == nil {
			go c.tellCamera(c.call, c.camera)
		}
		go c.sweep()
	}
	if !c.waiting() {
		c.listen()
	}
	c.tell()
}

// unheard: nothing came from WhatsApp since the call was taken. It would say "Menyambungkan…" for ever.
func (c *session) unheard() {
	c.mu.Lock()
	still := c.state == Connecting
	c.mu.Unlock()
	if still {
		c.server.log.Warn().Str("call", c.id).Msg("No sound came from WhatsApp since the call was taken")
		c.end("relay", func(call Call) error { return call.HangUp() })
	}
}

// sweep takes the pictures away of those who stopped without a word.
func (c *session) sweep() {
	for range time.Tick(2 * time.Second) {
		c.mu.Lock()
		over := c.state == Ended
		c.mu.Unlock()
		if over {
			return
		}
		c.media.gallery.gone("")
	}
}

// listen: a call that was taken needs the page's sound. The caller holds the lock.
func (c *session) listen() {
	if c.up || c.mutes != nil {
		return
	}
	c.mutes = time.AfterFunc(silent, func() {
		c.end("sound", func(call Call) error { return call.HangUp() })
	})
}

// over: the call ended, on whichever side.
func (c *session) over(reason string) {
	c.mu.Lock()
	if c.state == Ended {
		c.mu.Unlock()
		return
	}
	if c.wish != "" {
		// it ended because this side hung up; why it did says more
		reason = c.wish
	}
	c.state = Ended
	c.reason = reason
	if c.left != nil {
		c.left.Stop()
	}
	if c.mutes != nil {
		c.mutes.Stop()
	}
	c.tell()
	c.mu.Unlock()
	line := c.server.log.Info().Str("call", c.id).Str("reason", reason)
	if c.media.out != nil {
		// "I hear nothing": did nothing come, or was it not played?
		came, sent, loudest := c.media.out.told()
		line = line.Int("heard", came).Int("to_page", sent).Float32("loudest", loudest)
		if g := c.media.gallery; g != nil {
			frames, given := g.told()
			line = line.Int("pictures", frames).Int("pictures_to_page", given)
		}
	}
	line.Msg("Call over")
	go c.media.close()
	time.AfterFunc(remembered, func() {
		c.server.mu.Lock()
		delete(c.server.calls, c.id)
		c.server.mu.Unlock()
	})
}

// end is this side's wish.
func (c *session) end(reason string, how func(Call) error) {
	c.mu.Lock()
	call := c.call
	cancel := c.cancel
	done := c.state == Ended
	if !done && c.wish == "" {
		c.wish = reason
	}
	c.mu.Unlock()
	if done {
		return
	}
	if cancel != nil {
		cancel()
	}
	if call != nil {
		if err := how(call); err != nil {
			c.server.log.Warn().Err(err).Str("call", c.id).Msg("The other side may not have heard that the call is over")
		}
	}
	c.over(reason)
}

func (c *session) accept(camera bool) {
	c.mu.Lock()
	c.camera = camera
	call := c.call
	ringing := c.state == Ringing
	c.mu.Unlock()
	if call == nil || !ringing {
		return
	}
	c.become(Connecting)
	go func() {
		ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
		defer cancel()
		if err := call.Accept(ctx); err != nil {
			c.server.log.Err(err).Str("call", c.id).Msg("The call cannot be taken")
			c.end("failed", func(call Call) error { return call.HangUp() })
		}
	}()
}

func (c *session) mute(on bool) {
	c.mu.Lock()
	c.muted = on
	call := c.call
	c.mu.Unlock()
	if call == nil {
		return
	}
	go func() {
		ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
		defer cancel()
		if err := call.Mute(ctx, on); err != nil {
			c.server.log.Debug().Err(err).Str("call", c.id).Msg("The other side was not told of the microphone")
		}
	}()
}

// enter is a page that shows the call, until the returned function is called.
func (c *session) enter(page chan toThePage) func() {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.pages[page] = struct{}{}
	if c.left != nil {
		c.left.Stop()
		c.left = nil
	}
	put(page, c.now())
	return func() {
		c.mu.Lock()
		defer c.mu.Unlock()
		delete(c.pages, page)
		// one that rings here rings elsewhere too: the person may take it on the phone
		if len(c.pages) == 0 && c.state != Ended && (!c.waiting() || c.cancel != nil) {
			c.left = time.AfterFunc(alone, func() {
				c.end("page-gone", func(call Call) error { return call.HangUp() })
			})
		}
	}
}

// onLink: the page's sound came or went.
func (c *session) onLink(up bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.up = up
	if c.mutes != nil {
		c.mutes.Stop()
		c.mutes = nil
	}
	if !up && c.state != Ended && !c.waiting() {
		c.listen()
	}
}
