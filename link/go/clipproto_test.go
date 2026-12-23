package main

import (
	"bytes"
	"encoding/binary"
	"encoding/hex"
	"errors"
	"io"
	"os"
	"strconv"
	"strings"
	"testing"
)

func tok(s string) [tokenLen]byte {
	t, ok := tokenField(s)
	if !ok {
		panic("token too long")
	}
	return t
}

// The vector file pins the daemon's parser and the app's encoder to the same bytes.
func TestClipboardVectors(t *testing.T) {
	raw, err := os.ReadFile("../testdata/clipboard-vectors.txt")
	if err != nil {
		t.Fatal(err)
	}
	n := 0
	for _, line := range strings.Split(string(raw), "\n") {
		if line == "" || line[0] == '#' {
			continue
		}
		f := strings.Split(line, "|")
		if len(f) != 5 {
			t.Fatalf("bad vector line %q", line)
		}
		name := f[0]
		m, _ := strconv.Atoi(f[1])
		text, _ := hex.DecodeString(f[3])
		want, _ := hex.DecodeString(f[4])
		n++

		got, err := encodeClipFrame(pasteMethod(m), tok(f[2]), text)
		if err != nil || !bytes.Equal(got, want) {
			t.Errorf("%s: encode = %x, %v; want %x", name, got, err, want)
		}
		h, err := parseClipHeader(want)
		if err != nil {
			t.Errorf("%s: parse: %v", name, err)
			continue
		}
		var legacy *phoneRegistry
		_, accepted := legacy.authorize(h.token, tok(f[2]), false)
		if h.method != pasteMethod(m) || int(h.length) != len(text) || !accepted {
			t.Errorf("%s: parsed %+v", name, h)
		}
		if !bytes.Equal(want[clipHeaderLen:], text) {
			t.Errorf("%s: payload mismatch", name)
		}
	}
	if n < 5 {
		t.Fatalf("only %d vectors read", n)
	}
}

func frameWith(mutate func(b []byte)) []byte {
	b, err := encodeClipFrame(pasteCtrlV, tok("t"), []byte("hi"))
	if err != nil {
		panic(err)
	}
	mutate(b)
	return b
}

func TestParseClipHeaderRejects(t *testing.T) {
	cases := []struct {
		name string
		buf  []byte
		want error
	}{
		{"short", frameWith(func([]byte) {})[:clipHeaderLen-1], io.ErrUnexpectedEOF},
		{"magic", frameWith(func(b []byte) { b[0] = 'X' }), errClipMagic},
		{"audio magic", frameWith(func(b []byte) { copy(b, "VPRT") }), errClipMagic},
		{"version", frameWith(func(b []byte) { b[4] = 2 }), errClipVersion},
		{"op", frameWith(func(b []byte) { b[5] = 9 }), errClipOp},
		{"method", frameWith(func(b []byte) { b[6] = byte(pasteMethodMax) + 1 }), errClipMethod},
		{"reserved", frameWith(func(b []byte) { b[7] = 1 }), errClipReserved},
		{"too large", frameWith(func(b []byte) { binary.BigEndian.PutUint32(b[8:12], maxClipboardLen+1) }), errClipTooLarge},
		{"huge", frameWith(func(b []byte) { binary.BigEndian.PutUint32(b[8:12], 0xffffffff) }), errClipTooLarge},
	}
	for _, c := range cases {
		if _, err := parseClipHeader(c.buf); !errors.Is(err, c.want) {
			t.Errorf("%s: err = %v, want %v", c.name, err, c.want)
		}
	}
	// The limit itself is accepted.
	b := frameWith(func(b []byte) { binary.BigEndian.PutUint32(b[8:12], maxClipboardLen) })
	if h, err := parseClipHeader(b); err != nil || h.length != maxClipboardLen {
		t.Errorf("limit: %+v, %v", h, err)
	}
}

func TestClipTokenCheck(t *testing.T) {
	h, _ := parseClipHeader(frameWith(func([]byte) {}))
	var legacy *phoneRegistry
	if _, ok := legacy.authorize(h.token, tok("t"), false); !ok {
		t.Error("right token rejected")
	}
	for _, wrong := range []string{"", "u", "tt"} {
		if _, ok := legacy.authorize(h.token, tok(wrong), false); ok {
			t.Errorf("token %q accepted", wrong)
		}
	}
}

func TestEncodeClipFrameRejects(t *testing.T) {
	if _, err := encodeClipFrame(pasteCtrlV, tok(""), []byte("a\x00b")); !errors.Is(err, errClipText) {
		t.Errorf("NUL: %v", err)
	}
	if _, err := encodeClipFrame(pasteCtrlV, tok(""), []byte{0xff, 0xfe}); !errors.Is(err, errClipText) {
		t.Errorf("invalid UTF-8: %v", err)
	}
	if _, err := encodeClipFrame(pasteCtrlV, tok(""), make([]byte, maxClipboardLen+1)); !errors.Is(err, errClipTooLarge) {
		t.Errorf("oversize: %v", err)
	}
	if _, err := encodeClipFrame(pasteMethodMax+1, tok(""), nil); !errors.Is(err, errClipMethod) {
		t.Errorf("method: %v", err)
	}
}

func TestParsePasteMethod(t *testing.T) {
	for i := pasteCtrlV; i <= pasteMethodMax; i++ {
		got, err := parsePasteMethod(strings.ToUpper(i.String()))
		if err != nil || got != i {
			t.Errorf("%s: %v, %v", i, got, err)
		}
	}
	for _, bad := range []string{"", "default", "ctrl-v", "shift+insert"} {
		if _, err := parsePasteMethod(bad); err == nil {
			t.Errorf("%q accepted", bad)
		}
	}
}

func TestStatusFor(t *testing.T) {
	if statusFor(errClipTooLarge) != clipTooLarge || statusFor(errClipToken) != clipAuth || statusFor(errClipMagic) != clipMalformed {
		t.Error("status mapping wrong")
	}
}
