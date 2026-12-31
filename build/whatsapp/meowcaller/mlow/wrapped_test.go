package mlow

import (
	"math"
	"testing"
)

// The same sound, bare and wrapped, is the same sound.
func TestWrappedSoundIsHeard(t *testing.T) {
	enc, bare, wrap := NewMlowEncoder(), NewMlowDecoder(), NewMlowDecoder()
	var before []byte
	loud, frames := 0.0, 0
	for f := 0; f < 12; f++ {
		pcm := make([]float32, 960)
		for i := range pcm {
			at := float64(f*960+i) / 16000
			pcm[i] = float32(.3*math.Sin(2*math.Pi*180*at) + .15*math.Sin(2*math.Pi*540*at))
		}
		frame, err := enc.Encode(pcm)
		if err != nil {
			t.Fatal(err)
		}
		packet := append([]byte{0}, frame...)
		if before != nil && len(before) < 256 && f%2 == 1 {
			packet = append(append([]byte{0x86, byte(len(before)), 0}, before...), frame...)
		}
		before = frame
		a, b := bare.Decode(frame), wrap.Decode(packet)
		if len(a) != len(b) {
			t.Fatalf("frame %d: %d samples bare, %d wrapped", f, len(a), len(b))
		}
		for i := range a {
			if a[i] != b[i] {
				t.Fatalf("frame %d differs at %d", f, i)
			}
			loud += float64(a[i]) * float64(a[i])
			frames++
		}
	}
	if rms := math.Sqrt(loud / float64(frames)); rms < .02 {
		t.Fatalf("nothing is heard: %f", rms)
	}
}

func TestSilenceStaysSilence(t *testing.T) {
	for _, p := range [][]byte{{0x90}, {0x10, 1, 2}, append([]byte{0x10}, make([]byte, 30)...)} {
		if got := unwrapped(p); &got[0] != &p[0] {
			t.Fatalf("% x was unwrapped", p)
		}
	}
}
