package connector

// HomeSuite: WhatsApp calls from the chat page (pkg/hscalls), over this login's own connection.

import (
	"context"
	"fmt"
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
	phone := meowcaller.NewClient(wa.Client,
		meowcaller.WithPublicRelayIPv4(),
		meowcaller.WithLogger(log.Level(max(log.GetLevel(), zerolog.InfoLevel))),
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

// person is whom a chat is with.
func (l *callLine) person(ctx context.Context, room string) (types.JID, error) {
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
	if err != nil || (jid.Server != types.DefaultUserServer && jid.Server != types.HiddenUserServer) ||
		jid.IsBot() || l.wa.IsOwnJID(jid) {
		return types.EmptyJID, hscalls.ErrNoPerson
	}
	return jid.ToNonAD(), nil
}

func (l *callLine) Check(ctx context.Context, room string) error {
	_, err := l.person(ctx, room)
	return err
}

func (l *callLine) Dial(ctx context.Context, room string) (hscalls.Call, error) {
	jid, err := l.person(ctx, room)
	if err != nil {
		return nil, err
	}
	call, err := l.phone.CallWithOptions(ctx, jid.String(), meowcaller.CallOptions{})
	if err != nil {
		return nil, err
	}
	return &waCall{call}, nil
}

// incoming: the message in the chat (handleWACallStart) carries the same ID, so the page finds the call.
func (l *callLine) incoming(call *meowcaller.Call) {
	server := hscalls.Get(l.wa.Main.Bridge.Log)
	if server == nil || call.IsGroup() || !server.Ring(l, &waCall{call}) {
		// no "no" to the caller: the phone goes on ringing
		call.DismissUnanswered()
	}
}

type waCall struct{ *meowcaller.Call }

func (c *waCall) Accept(ctx context.Context) error {
	if err := c.AnswerContext(ctx); err != nil {
		return err
	}
	if c.IsSendingVideo() {
		// a video call is taken with the sound alone: the other phone is told that there is no camera here
		if err := c.SetVideoEnabledContext(ctx, false); err != nil {
			zerolog.Ctx(ctx).Debug().Err(err).Msg("The other side was not told of the camera")
		}
	}
	return nil
}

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
			msg.Parts[0].Content.Body = fmt.Sprintf("📞 %s (grup): jawab di HP", what)
			return msg, nil
		}
		msg.Parts[0].Content.Body = "📞 " + what
		msg.Parts[0].Extra = map[string]any{"com.homesuite.call": map[string]any{"id": callID, "at": ts.UnixMilli()}}
		return msg, nil
	}
}
