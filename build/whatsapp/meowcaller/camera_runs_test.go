package meowcaller

import (
	"testing"
	"time"

	waBinary "go.mau.fi/whatsmeow/binary"
)

func TestPicturesThatGoOnAreShownAgain(t *testing.T) {
	c := &Call{phase: CallPhaseActive}
	open := func() bool { _, ok := c.directCameraScope(); return ok }
	c.recordVideoState(VideoState{Raw: 1, Active: true})
	c.recordVideoState(VideoState{Raw: 6})
	before, _ := c.directCameraScope()
	if open() || c.cameraRunsOn(time.Now()) || open() {
		t.Fatal("what was still on its way is no camera")
	}
	if !c.cameraRunsOn(time.Now().Add(3*time.Second)) || !open() {
		t.Fatal("pictures that go on are left out")
	}
	if now, _ := c.directCameraScope(); now == before {
		t.Fatal("old and new pictures are mixed")
	}
	if c.cameraRunsOn(time.Now().Add(time.Hour)) {
		t.Fatal("it is on already")
	}
}

// A phone said 4 for how it was held, and its camera counted as off ever after.
func TestAnOddOrientationStillTurnsTheCameraOn(t *testing.T) {
	e, m, _ := incomingForTest(t)
	m.call.phase = CallPhaseActive
	say := func(state, turn string) {
		v := waBinary.Node{Tag: "video", Attrs: waBinary.Attrs{"call-id": m.call.id, "call-creator": m.creator, "state": state, "device_orientation": turn}}
		outer := waBinary.Node{Tag: "call", Attrs: waBinary.Attrs{"from": m.from}, Content: []waBinary.Node{v}}
		e.onVideoStanza(&v, m, &outer, 0)
	}
	say("6", "0")
	if _, open := m.call.directCameraScope(); open {
		t.Fatal("the camera stopped")
	}
	say("1", "4")
	if _, open := m.call.directCameraScope(); !open {
		t.Fatal("the camera is on")
	}
}

// The phone of the other side took 0 for the end of all pictures, its own too.
func TestACameraThatIsOffIsStopped(t *testing.T) {
	e, m, sent := incomingForTest(t)
	m.call.phase = CallPhaseActive
	m.videoMode, m.localVideo = true, true
	for _, on := range []bool{false, true} {
		if err := e.setVideoEnabled(t.Context(), m.call, on); err != nil {
			t.Fatal(err)
		}
	}
	var states []string
	for _, node := range *sent {
		if video := findChild(&node, "video"); video != nil {
			states = append(states, video.AttrGetter().String("state"))
		}
	}
	if len(states) != 2 || states[0] != "6" || states[1] != "1" {
		t.Fatalf("said %v", states)
	}
}

func TestAMissingPictureIsAskedForAgain(t *testing.T) {
	q := newVideoFeedbackQueue()
	r := &participantAudioReceiver{videoSSRC: 7}
	now := time.Now()
	ticket := q.bind(videoFeedbackScope{receiver: r, ssrc: 7}, now)
	q.observe(ticket, true, now)
	asked := func(at time.Time) bool { one, _, _ := q.claim(at); return one != nil }
	for asked(now) {
		now = now.Add(videoPLIInterval)
	}
	if asked(now.Add(5 * time.Second)) {
		t.Fatal("still open")
	}
	now = now.Add(5 * time.Second)
	q.again(now)
	if !asked(now) {
		t.Fatal("not asked for again")
	}
	q.observe(ticket, false, now)
	q.again(now.Add(5 * time.Second))
	if asked(now.Add(5 * time.Second)) {
		t.Fatal("it is there")
	}
}
