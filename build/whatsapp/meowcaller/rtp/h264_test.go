package rtp

import (
	"bytes"
	"strings"
	"testing"
)

// A picture that others need comes in pieces, with its settings (SPS, PPS) in front of it in the same unit.
func TestPiecesThatNameTheirImportanceDifferently(t *testing.T) {
	inner := append([]byte{0x42, 0xc0, 0x1e, 1, 2, 3, 0, 0, 0, 1, 0x68, 9, 9, 0, 0, 0, 1, 0x65}, bytes.Repeat([]byte{0xab}, 60)...)
	third := len(inner) / 3
	for name, c := range map[string]struct {
		first, later, kind byte
	}{
		"all alike":        {0x7c, 0x7c, 7},
		"none of it said":  {0x1c, 0x1c, 7},
		"only the first":   {0x7c, 0x1c, 7},
		"and another kind": {0x7c, 0x5c, 5},
	} {
		var a H264AccessUnitAssembler
		a.RequireKeyframe()
		push := func(seq uint16, last bool, head []byte, part []byte) ([]byte, bool) {
			unit, whole, _ := a.Push(seq, 9, last, append(head, part...))
			return unit, whole
		}
		push(1, false, []byte{c.first, 0x87}, inner[:third])
		push(2, false, []byte{c.later, c.kind}, inner[third:2*third])
		unit, whole := push(3, true, []byte{c.later, 0x40 | c.kind}, inner[2*third:])
		if !whole || !AUHasIDR(unit) || len(SplitAnnexB(unit)) != 3 {
			t.Fatalf("%s: %v %s", name, whole, a.Refused())
		}
	}
}

func TestAPieceThatIsMissing(t *testing.T) {
	var a H264AccessUnitAssembler
	a.RequireKeyframe()
	a.Push(1, 9, false, []byte{0x7c, 0x85, 1, 2, 3})
	if _, whole, _ := a.Push(3, 9, true, []byte{0x7c, 0x45, 4, 5, 6}); whole {
		t.Fatal("a picture with a hole was handed out")
	}
	if s := a.Refused(); !strings.Contains(s, "packets 7c857c45") || !strings.Contains(s, "damaged true") {
		t.Fatal(s)
	}
}
