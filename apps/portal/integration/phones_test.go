//go:build linux

package integration

import (
	"bytes"
	"crypto/aes"
	"crypto/cipher"
	"crypto/sha256"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"net"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

var sharedInput = strings.Repeat("1", 32)

func (p phone) id() string {
	sum := sha256.Sum256([]byte("voiceportal-phone-id-v1:" + p.Token))
	return hex.EncodeToString(sum[:8])
}

func (f *fixture) request(c net.Conn, op byte, token string, data []byte) (byte, []byte) {
	f.Helper()
	must(f.T, c.SetDeadline(time.Now().Add(2*time.Second)))
	frame := make([]byte, 44)
	copy(frame, "VPCT")
	frame[4], frame[5] = 1, op
	binary.BigEndian.PutUint32(frame[8:12], uint32(len(data)))
	copy(frame[12:], token)
	_, err := c.Write(append(frame, data...))
	must(f.T, err)
	header := f.read(c, 12)
	if string(header[:4]) != "VPCR" || header[4] != 1 || header[5] != op || header[7] != 0 {
		f.Fatal("bad VPCR reply")
	}
	return header[6], f.read(c, int(binary.BigEndian.Uint32(header[8:])))
}

func (f *fixture) control(addr string, op byte, token string, want byte) []byte {
	f.Helper()
	c := f.connect(addr)
	defer c.Close()
	var data []byte
	if op == 1 {
		data = make([]byte, 8)
	}
	got, b := f.request(c, op, token, data)
	if got != want {
		f.Fatalf("operation %d returned status %d, want %d", op, got, want)
	}
	return b
}

func (f *fixture) clipboard(addr, token string, want byte) {
	f.Helper()
	c := f.connect(addr)
	defer c.Close()
	must(f.T, c.SetDeadline(time.Now().Add(2*time.Second)))
	h := make([]byte, 44)
	copy(h, "VPCL")
	h[4], h[5] = 1, 1
	copy(h[12:], token)
	_, err := c.Write(h)
	must(f.T, err)
	if got := f.read(c, 1)[0]; got != want {
		f.Fatalf("clipboard status %d, want %d", got, want)
	}
}

type totals struct {
	Received uint64 `json:"received_total,string"`
	Rejected uint64 `json:"rejected_total,string"`
}

// Send only silence through the real VPRT receiver. The mock source has no
// consumer. Query a different, still trusted client to observe acceptance.
func (f *fixture) stream(addr, token, observer string, want *totals) func(accepted bool) {
	f.Helper()
	var grant struct {
		ID     string `json:"session_id"`
		Key    string `json:"key"`
		Prefix string `json:"nonce_prefix"`
	}
	must(f.T, json.Unmarshal(f.control(addr, 2, token, 0), &grant))
	decode := func(s string) []byte { b, err := hex.DecodeString(s); must(f.T, err); return b }
	block, err := aes.NewCipher(decode(grant.Key))
	must(f.T, err)
	aead, err := cipher.NewGCM(block)
	must(f.T, err)
	udp, err := net.Dial("udp4", addr)
	must(f.T, err)
	f.Cleanup(func() { udp.Close() })
	var seq uint32
	return func(accepted bool) {
		f.Helper()
		if accepted {
			want.Received++
		} else {
			want.Rejected++
		}
		seq++
		header := make([]byte, 32)
		copy(header, "VPRT")
		header[4], header[5] = 2, 1
		binary.BigEndian.PutUint32(header[8:12], 48000)
		binary.BigEndian.PutUint32(header[12:16], seq)
		copy(header[16:], decode(grant.ID))
		nonce := append(decode(grant.Prefix), header[12:16]...)
		_, err = udp.Write(aead.Seal(header, nonce, make([]byte, 1920), header))
		must(f.T, err)
		// Authorization itself refreshes the registry. Give the datagram
		// time to reach the receiver before asking about its counters.
		if !accepted {
			time.Sleep(30 * time.Millisecond)
		}
		for until := time.Now().Add(500 * time.Millisecond); time.Now().Before(until); time.Sleep(5 * time.Millisecond) {
			var health struct{ Audio totals }
			must(f.T, json.Unmarshal(f.control(addr, 1, observer, 0), &health))
			if health.Audio == *want {
				return
			}
		}
		f.Fatalf("UDP packet did not reach expected counter (accept=%t)", accepted)
	}
}

func TestPhoneAccess(t *testing.T) {
	f := newFixture(t)
	primary := f.start(true)
	secondary := f.start(false)
	a := f.pair("First")
	b := f.pair("Second")
	if a.Token == b.Token || a.Input == b.Input {
		t.Fatal("credentials reused")
	}
	f.cli("-name-phone", a.id(), "First renamed")
	list := f.cli("-list-phones")
	db, err := os.ReadFile(filepath.Join(f.dir, "phones.json"))
	must(t, err)
	for _, secret := range []string{a.Token, b.Token, a.Input, b.Input} {
		if bytes.Contains(list, []byte(secret)) || bytes.Contains(db, []byte(secret)) {
			t.Fatal("phone credential disclosed")
		}
	}
	if !bytes.Contains(list, []byte("First renamed")) || !bytes.Contains(list, []byte(b.id())) || bytes.Contains(list, []byte("verifier")) {
		t.Fatal("incorrect list")
	}
	// A and B share the same IP. Their grants must coexist even if a different
	// phone owns the single active microphone at the moment.
	var first, second totals
	one := f.stream(primary, a.Token, b.Token, &first)
	two := f.stream(primary, b.Token, b.Token, &first)
	other := f.stream(secondary, a.Token, b.Token, &second)
	legacy := f.stream(secondary, "shared-fixture", b.Token, &second)
	one(true)
	other(true)
	f.clipboard(primary, a.Token, 3) // Disabled, after authentication.
	f.control(primary, 2, a.Input, 2)
	f.control(f.input, 16, a.Token, 2)
	input := f.connect(f.input)
	if st, _ := f.request(input, 16, a.Input, nil); st != 0 {
		t.Fatalf("input open: %d", st)
	}
	if st, _ := f.request(input, 18, a.Input, []byte{1, 1}); st != 0 {
		t.Fatalf("button down: %d", st)
	}
	f.cli("-name-phone", b.id(), "Keep")
	if st, _ := f.request(input, 20, a.Input, nil); st != 0 {
		t.Fatal("rename invalidated input")
	}
	// Refresh both leases right before removal. Passing after ordinary
	// sender timeout would not prove that revocation freed the sources.
	refreshed := time.Now()
	one(true)
	other(true)
	start := time.Now()
	f.cli("-remove-phone", a.id())
	f.checkDisconnect(input, start)
	// Leave the secondary idle for one fallback watcher interval plus
	// scheduling slack. No control request can trigger its reload first.
	time.Sleep(350 * time.Millisecond)
	other(false)
	for _, address := range []string{primary, secondary} {
		f.control(address, 1, a.Token, 2)
		f.control(address, 2, a.Token, 2)
		f.control(address, 1, "shared-fixture", 0)
	}
	f.clipboard(primary, a.Token, 2)
	f.control(f.input, 16, a.Input, 2)
	one(false)
	two(true)
	legacy(true)
	if time.Since(refreshed) >= 2*time.Second {
		t.Fatal("replacement did not beat the ordinary sender timeout")
	}
	t.Logf("both receivers rejected old grants and accepted replacements after %v", time.Since(start))
	keep := f.reopen(b.Input)
	f.cli("-retire-shared")
	if st, _ := f.request(keep, 20, b.Input, nil); st != 0 {
		t.Fatal("retiring shared access disconnected individual phone")
	}
	f.control(primary, 1, "shared-fixture", 2)
	f.control(f.input, 16, sharedInput, 2)
	// Authenticate against the secondary too, so its fallback watcher need not win a race.
	f.control(secondary, 1, "shared-fixture", 2)
	legacy(false)
	two(true)
	final := f.cli("-list-phones")
	if bytes.Contains(final, []byte(a.id())) || !bytes.Contains(final, []byte(b.id())) || !bytes.Contains(final, []byte(`"shared_enabled":false`)) {
		t.Fatal("incorrect final roster")
	}
}

// Exercise both ways to remove a live session. The receiver admits a single
// controller, so retirement with an individual controller is a separate case.
func TestRetireActiveSharedInput(t *testing.T) {
	f := newFixture(t)
	f.start(true)
	keep := f.pair("Keep")
	input := f.connect(f.input)
	if st, _ := f.request(input, 16, sharedInput, nil); st != 0 {
		t.Fatalf("shared input open: %d", st)
	}
	if st, _ := f.request(input, 18, sharedInput, []byte{1, 1}); st != 0 {
		t.Fatalf("shared button down: %d", st)
	}
	start := time.Now()
	f.cli("-retire-shared")
	f.checkDisconnect(input, start)
	f.control(f.input, 16, sharedInput, 2)
	replacement := f.reopen(keep.Input)
	if st, _ := f.request(replacement, 20, keep.Input, nil); st != 0 {
		t.Fatalf("replacement heartbeat: %d", st)
	}
}

// The injector exits after mouse-up. Only a briefly busy session is expected
// until the old process has been reaped and the single controller slot freed.
func (f *fixture) reopen(token string) net.Conn {
	f.Helper()
	for until := time.Now().Add(500 * time.Millisecond); ; time.Sleep(5 * time.Millisecond) {
		c := f.connect(f.input)
		st, _ := f.request(c, 16, token, nil)
		if st == 0 {
			if time.Now().After(until) {
				f.Fatal("controller takeover exceeded 500 ms")
			}
			return c
		}
		c.Close()
		if st != 7 || time.Now().After(until) {
			f.Fatalf("surviving input open: %d", st)
		}
	}
}

func (f *fixture) checkDisconnect(input net.Conn, start time.Time) {
	t := f.T
	t.Helper()
	must(t, input.SetReadDeadline(time.Now().Add(800*time.Millisecond)))
	if n, err := input.Read(make([]byte, 1)); n != 0 || err == nil || os.IsTimeout(err) {
		t.Fatal("idle input connection was not revoked")
	}
	// Include the CLI itself. A slow command must not let a normal
	// three-second input idle timeout masquerade as live revocation.
	elapsed := time.Since(start)
	if elapsed >= 2*time.Second {
		t.Fatalf("controller disconnect took %v", elapsed)
	}
	t.Logf("command through input disconnect: %v", elapsed)
	for end := time.Now().Add(500 * time.Millisecond); ; time.Sleep(5 * time.Millisecond) {
		events, readErr := os.ReadFile(filepath.Join(filepath.Dir(f.config), "input"))
		if bytes.Contains(events, []byte("mouseup 1")) {
			break
		}
		if time.Now().After(end) {
			t.Fatalf("held button was not released: %q %v", events, readErr)
		}
	}
}
