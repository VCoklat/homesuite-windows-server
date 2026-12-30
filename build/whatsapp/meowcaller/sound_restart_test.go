package meowcaller

import "testing"

func TestSoundThatBeginsAnewIsPlayedOn(t *testing.T) {
	const step = FrameSamples
	var a audioTimestampAdmission
	at := uint32(85440)
	for range 200 {
		at += step
		if !a.accept(at) {
			t.Fatal("sound in order was left out")
		}
	}
	// late, twice and a little out of order: left out as ever
	if a.accept(at) || a.accept(at-step) || a.accept(at-2*step) {
		t.Fatal("late sound was played")
	}
	at += step
	if !a.accept(at) {
		t.Fatal("the next one was left out")
	}
	// far back: at once
	if !a.accept(960) || !a.accept(960+step) || a.restarts != 1 {
		t.Fatal("sound that began anew was left out")
	}
	// a little back: after a few in a row
	at = 960 + step + 40000
	a.accept(at)
	played := 0
	for i := range uint32(10) {
		if a.accept(at - 30000 + i*step) {
			played++
		}
	}
	if played != 7 {
		t.Fatalf("%d of 10 were played", played)
	}
}

func TestTheSameNumberAtAnotherTimeIsAnotherPacket(t *testing.T) {
	s := seenPackets{}
	if s.again(1, 5, 1000) || !s.again(1, 5, 1000) {
		t.Fatal("the same packet of another relay")
	}
	if s.again(1, 5, 9000) {
		t.Fatal("a stream that began anew was left out")
	}
}
