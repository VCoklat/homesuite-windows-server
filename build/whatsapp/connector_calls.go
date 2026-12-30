package connector

// HomeSuite: WhatsApp calls from the chat page (pkg/hscalls), over this login's own connection.

import (
	"cmp"
	"context"
	"os"
	"slices"
	"strings"
	"sync/atomic"
	"time"

	"github.com/purpshell/meowcaller"
	"github.com/rs/zerolog"
	"go.mau.fi/whatsmeow"
	"go.mau.fi/whatsmeow/types"
	"maunium.net/go/mautrix/bridgev2"
	"maunium.net/go/mautrix/event"
	"maunium.net/go/mautrix/id"

	"go.mau.fi/mautrix-whatsapp/pkg/hscalls"
	"go.mau.fi/mautrix-whatsapp/pkg/waid"
)

type callLine struct {
	wa     *WhatsAppClient
	client *whatsmeow.Client
	phone  *meowcaller.Client
}

// attachCalls must come before the login connects: the library takes the answers to calls out of the connection.
// Without it, or when it does not fit this version of the bridge, everything else goes on as ever.
func (wa *WhatsAppClient) attachCalls() {
	server := hscalls.Get(wa.Main.Bridge.Log)
	if server == nil || wa.Client == nil {
		return
	}
	log := wa.UserLogin.Log.With().Str("component", "calls").Logger()
	defer func() {
		if err := recover(); err != nil {
			log.Error().Any("panic", err).Msg("Calls are off for this login")
		}
	}()
	level := zerolog.InfoLevel
	if os.Getenv("HOMESUITE_CALLS_DEBUG") == "1" {
		level = zerolog.DebugLevel
	} else {
		level = max(log.GetLevel(), level)
	}
	phone := meowcaller.NewClient(wa.Client,
		meowcaller.WithPublicRelayIPv4(),
		meowcaller.WithLogger(log.Level(level)),
	)
	if err := phone.VerifyCallAdapter(); err != nil {
		log.Err(err).Msg("Calls are off for this login: the call library does not fit this version of the bridge")
		return
	}
	line := &callLine{wa: wa, client: wa.Client, phone: phone}
	phone.OnIncomingCall(line.incoming)
	server.Add(line)
}

func (l *callLine) Owner() string { return string(l.wa.UserLogin.UserMXID) }

// chat is whom, or which group, a chat is with.
func (l *callLine) chat(ctx context.Context, room string) (types.JID, error) {
	if l.wa.Client != l.client || !l.client.IsConnected() || !l.client.IsLoggedIn() {
		return types.EmptyJID, hscalls.ErrNotConnected
	}
	portal, err := l.wa.Main.Bridge.GetPortalByMXID(ctx, id.RoomID(room))
	if err != nil {
		return types.EmptyJID, err
	} else if portal == nil || (portal.Receiver != "" && portal.Receiver != l.wa.UserLogin.ID) {
		return types.EmptyJID, hscalls.ErrNoPerson
	}
	jid, err := waid.ParsePortalID(portal.ID)
	if err != nil {
		return types.EmptyJID, hscalls.ErrNoPerson
	}
	if jid.Server == types.GroupServer {
		return jid, nil
	}
	if (jid.Server != types.DefaultUserServer && jid.Server != types.HiddenUserServer) || jid.IsBot() || l.wa.IsOwnJID(jid) {
		return types.EmptyJID, hscalls.ErrNoPerson
	}
	return jid.ToNonAD(), nil
}

func (l *callLine) Check(ctx context.Context, room string) (bool, error) {
	jid, err := l.chat(ctx, room)
	return jid.Server == types.GroupServer, err
}

func (l *callLine) Dial(ctx context.Context, room string, wish hscalls.Wish) (hscalls.Call, error) {
	jid, err := l.chat(ctx, room)
	if err != nil {
		return nil, err
	}
	var call *meowcaller.Call
	switch {
	case jid.Server != types.GroupServer:
		call, err = l.phone.CallWithOptions(ctx, jid.String(), meowcaller.CallOptions{Video: wish.Video})
	case len(wish.Who) == 1:
		// WhatsApp has no group call with one: that is a call
		call, err = l.phone.CallWithOptions(ctx, wish.Who[0], meowcaller.CallOptions{Video: wish.Video})
	default:
		call, err = l.phone.GroupCallByIDWithOptions(ctx, jid.String(), meowcaller.GroupCallOptions{
			Targets: wish.Who, Video: wish.Video, AvailableOnly: true,
		})
	}
	if err != nil {
		return nil, err
	}
	return &waCall{Call: call, line: l}, nil
}

// named is what the person who calls knows somebody as.
// one: the same name for somebody, whether WhatsApp calls them by their number or by their hidden address
func (l *callLine) one(jid types.JID) string {
	jid = jid.ToNonAD()
	if jid.Server == types.DefaultUserServer {
		ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
		defer cancel()
		if hidden, err := l.client.Store.LIDs.GetLIDForPN(ctx, jid); err == nil && !hidden.IsEmpty() {
			return hidden.ToNonAD().String()
		}
	}
	return jid.String()
}

func (l *callLine) named(ctx context.Context, jids ...types.JID) hscalls.Person {
	var person hscalls.Person
	pushed := ""
	for _, jid := range jids {
		if jid.IsEmpty() {
			continue
		}
		jid = jid.ToNonAD()
		if person.ID == "" {
			person.ID = jid.String()
		}
		if jid.Server == types.HiddenUserServer {
			if number, err := l.client.Store.LIDs.GetPNForLID(ctx, jid); err == nil && !number.IsEmpty() {
				jids = append(jids, number)
			}
		} else if jid.Server == types.DefaultUserServer && person.Number == "" {
			person.Number = "+" + jid.User
		}
		contact, err := l.client.Store.Contacts.GetContact(ctx, jid)
		if err != nil || !contact.Found {
			continue
		}
		if person.Name == "" {
			person.Name = contact.FullName
		}
		if pushed == "" {
			pushed = contact.PushName
		}
	}
	for _, other := range []string{pushed, person.Number, "Seseorang"} {
		if person.Name == "" {
			person.Name = other
		}
	}
	return person
}

// People: the members of a group, and after them those in the address book.
func (l *callLine) People(ctx context.Context, room string, all bool) ([]hscalls.Person, error) {
	jid, err := l.chat(ctx, room)
	if err != nil {
		return nil, err
	}
	var out []hscalls.Person
	in := func(a, b hscalls.Person) int {
		return cmp.Compare(strings.ToLower(a.Name), strings.ToLower(b.Name))
	}
	known := map[string]bool{jid.String(): true}
	if jid.Server == types.GroupServer {
		info, err := l.client.GetGroupInfo(ctx, jid)
		if err != nil {
			return nil, err
		}
		for _, member := range info.Participants {
			if l.wa.IsOwnJID(member.JID) || l.wa.IsOwnJID(member.PhoneNumber) || l.wa.IsOwnJID(member.LID) {
				continue
			}
			person := l.named(ctx, member.JID, member.PhoneNumber, member.LID)
			known[strings.TrimPrefix(person.Number, "+")+"@"+types.DefaultUserServer] = true
			out = append(out, person)
		}
		slices.SortFunc(out, in)
	}
	if all {
		members := len(out)
		contacts, err := l.client.Store.Contacts.GetAllContacts(ctx)
		if err != nil {
			return nil, err
		}
		for who, contact := range contacts {
			if who.Server != types.DefaultUserServer || contact.FullName == "" || who.IsBot() || l.wa.IsOwnJID(who) || known[who.ToNonAD().String()] {
				continue
			}
			out = append(out, hscalls.Person{ID: who.ToNonAD().String(), Name: contact.FullName, Number: "+" + who.User})
		}
		slices.SortFunc(out[members:], in)
	}
	return out, nil
}

// incoming: the message in the chat (handleWACallStart) carries the same ID, so the page finds the call.
func (l *callLine) incoming(call *meowcaller.Call) {
	server := hscalls.Get(l.wa.Main.Bridge.Log)
	if server == nil || !server.Ring(l, &waCall{Call: call, line: l}) {
		// no "no" to the caller: the phone goes on ringing
		call.DismissUnanswered()
	}
}

type waCall struct {
	*meowcaller.Call
	line *callLine
	// the page said what the camera is to do
	told atomic.Bool
}

func (c *waCall) Group() bool  { return c.IsGroup() }
func (c *waCall) Peer() string { return c.Call.Peer().ToNonAD().String() }

func (c *waCall) Camera(ctx context.Context, on bool) error {
	c.told.Store(true)
	return c.SetVideoEnabledContext(ctx, on)
}

func (c *waCall) Show(unit []byte, lasts time.Duration) error {
	return c.SendVideoWithDuration(unit, lasts)
}

func (c *waCall) Invite(ctx context.Context, who string) error {
	target, err := types.ParseJID(who)
	if err != nil {
		return err
	}
	if state, ok := c.GroupState(); ok {
		for _, there := range state.Participants {
			if there.JID.ToNonAD() == target || there.PN.ToNonAD() == target {
				return c.RingParticipant(ctx, there.JID.ToNonAD().String())
			}
		}
	}
	return c.AddParticipant(ctx, target.String())
}

func (c *waCall) Pictures(show func(hscalls.Picture), gone func(string), wanted func()) {
	c.OnParticipantVideoFrame(func(frame meowcaller.ParticipantVideoFrame) {
		who := c.Peer()
		if c.IsGroup() && !frame.Sender.IsEmpty() {
			who = c.line.one(frame.Sender)
		}
		show(hscalls.Picture{
			Who: who, Unit: frame.AccessUnit, Stamp: frame.Timestamp, Turn: hscalls.Upright(frame.Orientation), Again: frame.RequestKeyframe,
		})
	})
	c.OnVideoKeyframeRequest(wanted)
	c.OnVideoState(func(state meowcaller.VideoState) {
		if state.Upgrade {
			// the other side turns its camera on: it is looked at, and ours stays as it is
			go func() {
				ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
				defer cancel()
				if err := c.AutoAcceptVideo(ctx, state.UpgradeGeneration); err != nil {
					c.line.wa.UserLogin.Log.Warn().Err(err).Msg("The other side's camera could not be accepted")
				}
			}()
		} else if !state.Active && !c.IsGroup() {
			gone(c.Peer())
		}
	})
}

func (c *waCall) OnPeople(fn func([]hscalls.Person)) {
	c.OnGroupState(func(state meowcaller.GroupCallState) {
		ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
		defer cancel()
		var people []hscalls.Person
		for _, there := range state.Participants {
			if c.line.wa.IsOwnJID(there.JID) || c.line.wa.IsOwnJID(there.PN) {
				continue
			}
			person := c.line.named(ctx, there.JID, there.PN)
			person.ID = c.line.one(there.JID)
			person.Here = there.State == "connected"
			for _, device := range there.Devices {
				person.Muted = person.Muted || device.Media.Microphone == "muted"
			}
			people = append(people, person)
		}
		fn(people)
	})
}

func (c *waCall) Accept(ctx context.Context) error {
	if err := c.AnswerContext(ctx); err != nil {
		return err
	}
	if c.IsSendingVideo() {
		// The camera stays off until the page turns it on, and the other phone is told so. Not at once: the page turns it
		// on within a second as a rule, and "off" right after "taken" made the phone stop its own pictures.
		log := c.line.wa.UserLogin.Log
		time.AfterFunc(cameraComes, func() {
			if c.told.Load() || c.State() == meowcaller.CallPhaseEnded {
				return
			}
			ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
			defer cancel()
			if err := c.SetVideoEnabledContext(ctx, false); err != nil {
				log.Debug().Err(err).Msg("The other side was not told of the camera")
			}
		})
	}
	return nil
}

const cameraComes = 4 * time.Second

func (c *waCall) Leave() error {
	c.DismissUnanswered()
	return nil
}

func (c *waCall) Video() bool                             { return c.IsVideo() }
func (c *waCall) Decline() error                          { return c.Reject() }
func (c *waCall) HangUp() error                           { return c.Hangup() }
func (c *waCall) Mute(ctx context.Context, on bool) error { return c.SetMutedContext(ctx, on) }
func (c *waCall) Sound(from meowcaller.AudioSource, to meowcaller.AudioSink) {
	c.Play(from)
	c.Receive(to)
}

func (c *waCall) OnState(fn func(hscalls.State, string)) {
	c.OnStateChange(func(phase meowcaller.CallPhase) {
		switch phase {
		case meowcaller.CallPhaseRinging:
			fn(hscalls.Ringing, "")
		case meowcaller.CallPhaseConnecting:
			fn(hscalls.Connecting, "")
		case meowcaller.CallPhaseActive:
			fn(hscalls.Active, "")
		default:
		}
	})
	c.OnPeerAccept(func() { fn(hscalls.Connecting, "") })
	c.OnEnd(func(reason string) { fn(hscalls.Ended, reason) })
}

// withCall marks the message about an incoming call, for the page to ring by.
func withCall(callID string, group bool, ts time.Time) func(context.Context, *bridgev2.Portal, bridgev2.MatrixAPI, string) (*bridgev2.ConvertedMessage, error) {
	return func(ctx context.Context, portal *bridgev2.Portal, intent bridgev2.MatrixAPI, callType string) (*bridgev2.ConvertedMessage, error) {
		msg, err := convertCallStart(ctx, portal, intent, callType)
		if err != nil || hscalls.Get(portal.Bridge.Log) == nil {
			return msg, err
		}
		what := "Panggilan masuk"
		if callType == string(event.BeeperActionMessageCallTypeVideo) {
			what = "Panggilan video masuk"
		}
		if group {
			what += " (grup)"
		}
		msg.Parts[0].Content.Body = "📞 " + what
		msg.Parts[0].Extra = map[string]any{"com.homesuite.call": map[string]any{"id": callID, "at": ts.UnixMilli()}}
		return msg, nil
	}
}
