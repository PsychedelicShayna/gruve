package main

import (
	"bytes"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"io"
	"net"
	"os"
	"strconv"
	"strings"
	"syscall"
	"testing"
	"time"
)

func TestPortalSharedVectors(t *testing.T) {
	b, err := os.ReadFile("../testdata/portal-vectors.txt")
	if err != nil {
		t.Fatal(err)
	}
	for _, line := range strings.Split(string(b), "\n") {
		if line == "" || strings.HasPrefix(line, "#") {
			continue
		}
		f := strings.Split(line, "|")
		t.Run(f[0], func(t *testing.T) {
			frame, err := hex.DecodeString(f[4])
			if err != nil {
				t.Fatal(err)
			}
			payload, err := hex.DecodeString(f[3])
			if err != nil {
				t.Fatal(err)
			}
			op, err := strconv.Atoi(f[1])
			if err != nil {
				t.Fatal(err)
			}
			token, _ := tokenField(f[2])
			q, status := readPortal(bytes.NewReader(frame), token)
			actual := q.body
			if op != int(portalText) && op != int(portalAction) {
				actual = q.data[:len(payload)]
			}
			if status != clipOK || int(q.op) != op || !bytes.Equal(actual, payload) {
				t.Fatalf("wire decode: op=%d status=%d", q.op, status)
			}
		})
	}
}

func portalFrame(op byte, token string, payload []byte) []byte {
	b := make([]byte, 44+len(payload))
	copy(b, "VPCT")
	b[4] = 1
	b[5] = op
	binary.BigEndian.PutUint32(b[8:12], uint32(len(payload)))
	copy(b[12:44], token)
	copy(b[44:], payload)
	return b
}
func portalResponse(t *testing.T, r io.Reader, op byte) (byte, map[string]any) {
	t.Helper()
	var h [12]byte
	if _, err := io.ReadFull(r, h[:]); err != nil {
		t.Fatal(err)
	}
	if string(h[:4]) != "VPCR" || h[4] != 1 || h[5] != op || h[7] != 0 {
		t.Fatalf("bad response header %x", h)
	}
	n := binary.BigEndian.Uint32(h[8:])
	if n > 16384 {
		t.Fatal("oversized response")
	}
	b := make([]byte, n)
	if _, err := io.ReadFull(r, b); err != nil {
		t.Fatal(err)
	}
	var result map[string]any
	if err := json.Unmarshal(b, &result); err != nil {
		t.Fatal(err)
	}
	return h[6], result
}
func TestPortalRejectsBeforeBody(t *testing.T) {
	token, _ := tokenField("secret")
	for _, tc := range []struct {
		name   string
		mutate func([]byte)
		status byte
	}{
		{"auth", func(b []byte) { b[12] = 'X' }, clipAuth},
		{"version", func(b []byte) { b[4] = 2 }, portalUnsupported},
		{"reserved", func(b []byte) { b[7] = 1 }, clipMalformed},
		{"huge", func(b []byte) { binary.BigEndian.PutUint32(b[8:12], 1<<30) }, clipTooLarge},
		{"length", func(b []byte) { binary.BigEndian.PutUint32(b[8:12], 4) }, clipMalformed},
		{"operation", func(b []byte) { b[5] = 99 }, portalUnsupported},
	} {
		t.Run(tc.name, func(t *testing.T) {
			b := portalFrame(portalHealth, "secret", make([]byte, 8))
			tc.mutate(b)
			_, status := readPortal(bytes.NewReader(b[:44]), token)
			if status != tc.status {
				t.Fatalf("status=%d want %d", status, tc.status)
			}
		})
	}
}
func TestPortalInputBoundaries(t *testing.T) {
	var held [4]bool
	q := portalRequest{op: portalButton}
	q.data[0] = 1
	q.data[1] = 1
	args, err := inputArgs(q, &held)
	if err != nil || strings.Join(args, " ") != "mousedown 1" {
		t.Fatalf("%v %v", args, err)
	}
	held[1] = true
	q.data[1] = 2
	if _, err = inputArgs(q, &held); err == nil {
		t.Fatal("click released held drag")
	}
	// Scroll wheel buttons click even while a pointer button is held, but never press.
	for _, bad := range [][2]byte{{5, 1}, {7, 0}, {8, 2}, {0, 2}} {
		q.data[0], q.data[1] = bad[0], bad[1]
		if _, err = inputArgs(q, &held); err == nil {
			t.Fatalf("accepted button %d action %d", bad[0], bad[1])
		}
	}
	q = portalRequest{op: portalKey}
	binary.BigEndian.PutUint16(q.data[:2], 64)
	q.data[2] = 8
	key, err := decodeInputKey(q)
	if err != nil || key.id != 64 || key.mods != 8 || key.action != inputKeyTap {
		t.Fatalf("%+v %v", key, err)
	}
	q.data[2] = 16
	if _, err = decodeInputKey(q); err == nil {
		t.Fatal("accepted unknown modifier")
	}
	q.data[2] = 0
	for i, name := range []string{"semicolon", "colon", "minus", "period", "slash", "bar"} {
		binary.BigEndian.PutUint16(q.data[:2], uint16(65+i))
		key, err = decodeInputKey(q)
		if err != nil || portalKeys[key.id] != name {
			t.Fatalf("key %d: %+v %v", 65+i, key, err)
		}
	}
	for _, key := range []uint16{0, uint16(len(portalKeys))} {
		binary.BigEndian.PutUint16(q.data[:2], key)
		if _, err = decodeInputKey(q); err == nil {
			t.Fatalf("accepted out-of-range key %d", key)
		}
	}
	for id := 1; id < len(portalKeys); id++ {
		binary.BigEndian.PutUint16(q.data[:2], uint16(id))
		for action := inputKeyTap; action <= inputKeyRelease; action++ {
			q.data[3] = action
			if key, err := decodeInputKey(q); err != nil || key.id != id || key.action != action {
				t.Fatalf("key %d action %d: %+v %v", id, action, key, err)
			}
		}
	}
	q.data[3] = 3
	if _, err = decodeInputKey(q); err == nil {
		t.Fatal("accepted unknown key action")
	}
	q = portalRequest{op: portalMove}
	binary.BigEndian.PutUint16(q.data[:2], 2049)
	if _, err = inputArgs(q, &held); err == nil {
		t.Fatal("accepted oversized move")
	}
}
func TestPortalInputSafetyConfig(t *testing.T) {
	cfg := defaultConfig()
	cfg.Input = true
	if cfg.validate() == nil {
		t.Fatal("input enabled without explicit policy")
	}
	cfg.InputListen = []string{"127.0.0.1:49230"}
	cfg.InputToken = fixtureInputToken
	if cfg.validate() == nil {
		t.Fatal("input enabled without overlay allow-list")
	}
	if err := cfg.set("input_allow", "203.0.113.20,198.51.100.20"); err != nil {
		t.Fatal(err)
	}
	if err := cfg.validate(); err != nil {
		t.Fatal(err)
	}
	cfg.Token = cfg.InputToken
	if cfg.validate() == nil {
		t.Fatal("input reuses audio token")
	}
	cfg.Token = "audio"
	cfg.InputListen = []string{"0.0.0.0:49230"}
	if cfg.validate() == nil {
		t.Fatal("wildcard input allowed")
	}
}
func TestPortalHealthRealAudioReceipt(t *testing.T) {
	cfg := defaultConfig()
	cfg.Token = "test-audio"
	cfg.Clipboard = false
	token, _ := tokenField(cfg.Token)
	server := newClipServer(&cfg, token, newDesktop(&cfg))
	ln, err := testTLSListen(t)
	if err != nil {
		t.Fatal(err)
	}
	defer ln.Close()
	go server.serve(ln)
	udp, err := net.ListenPacket("udp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	defer udp.Close()
	r, w, err := os.Pipe()
	if err != nil {
		t.Fatal(err)
	}
	defer r.Close()
	defer w.Close()
	fd := int(w.Fd())
	if err := syscall.SetNonblock(fd, true); err != nil {
		t.Fatal(err)
	}
	done := make(chan error, 1)
	go func() { done <- run(udp, &pipeSource{fd: fd}, &cfg, &server.sessions, server.health) }()
	defer func() { udp.Close(); <-done }()
	phone, err := net.Dial("udp", udp.LocalAddr().String())
	if err != nil {
		t.Fatal(err)
	}
	defer phone.Close()
	_, p, _ := net.SplitHostPort(phone.LocalAddr().String())
	port, _ := strconv.Atoi(p)
	body := make([]byte, 8)
	binary.BigEndian.PutUint16(body, uint16(port))
	body[2] = 3
	binary.BigEndian.PutUint32(body[4:], 0)
	probe := func(body []byte) map[string]any {
		t.Helper()
		c, err := testTLSDial(t, ln.Addr().String())
		if err != nil {
			t.Fatal(err)
		}
		defer c.Close()
		c.SetDeadline(time.Now().Add(time.Second))
		c.Write(portalFrame(portalHealth, cfg.Token, body))
		status, result := portalResponse(t, c, portalHealth)
		if status != 0 {
			t.Fatalf("health %d %v", status, result)
		}
		return result["audio"].(map[string]any)
	}
	probe(body) // Start receiver level lease before known audio.
	grant := testAudioGrant(t, ln.Addr().String(), cfg.Token)
	pcm := make([]byte, 1920)
	for i := 0; i < len(pcm); i += 2 {
		binary.LittleEndian.PutUint16(pcm[i:], 16384)
	}
	phone.Write(testSeal(t, grant, 0, pcm))
	read := make([]byte, 1920)
	r.SetReadDeadline(time.Now().Add(time.Second))
	if _, err := io.ReadFull(r, read); err != nil {
		t.Fatal(err)
	}
	a := probe(body)
	// The FIFO reader can wake between write(2) and publication of its counter.
	deadline := time.Now().Add(time.Second)
	for a["written_total"] != "1" && time.Now().Before(deadline) {
		time.Sleep(time.Millisecond)
		a = probe(body)
	}
	if a["peer_matches"] != true || a["sequence_seen"] != true || a["received_total"] != "1" || a["written_total"] != "1" {
		t.Fatalf("receipt: %v", a)
	}
	levels := a["levels"].(map[string]any)
	if v := levels["peak_dbfs"].(float64); v < -6.1 || v > -6.0 {
		t.Fatalf("level=%v", v)
	}
	grant = testAudioGrant(t, ln.Addr().String(), cfg.Token)
	phone.Write(testSeal(t, grant, 0, pcm))
	if _, err := io.ReadFull(r, read); err != nil {
		t.Fatal(err)
	}
	a = probe(body)
	if a["received_total"] != "2" {
		t.Fatalf("key rotation %v", a)
	}
	binary.BigEndian.PutUint16(body, uint16(port+1))
	a = probe(body)
	if a["peer_matches"] != false || a["sequence_seen"] != false {
		t.Fatalf("attributed another endpoint: %v", a)
	}
	server.health.mu.Lock()
	for i := range server.health.receipts {
		server.health.receipts[i].at = server.health.receipts[i].at.Add(-3 * time.Second)
	}
	server.health.last.at = server.health.last.at.Add(-3 * time.Second)
	server.health.mu.Unlock()
	a = probe(body)
	if a["accepted_recent"] != float64(0) {
		t.Fatalf("stale packets counted %v", a)
	}
}

func TestPortalInputRealX11(t *testing.T) {
	x := startScratchX(t)
	cfg := defaultConfig()
	cfg.Input = true
	if err := cfg.set("input_allow", "127.0.0.1"); err != nil {
		t.Fatal(err)
	}
	cfg.InputToken = fixtureInputToken
	cfg.SessionDisplay = x.display
	srv := newInputServer(newClipServer(&cfg, [32]byte{}, newDesktop(&cfg)))
	ln, err := testTLSListen(t)
	if err != nil {
		t.Fatal(err)
	}
	defer srv.close()
	defer ln.Close()
	go srv.serve(ln)
	c, err := testTLSDial(t, ln.Addr().String())
	if err != nil {
		t.Fatal(err)
	}
	defer c.Close()
	c.SetDeadline(time.Now().Add(10 * time.Second))
	send := func(op byte, body []byte) {
		t.Helper()
		if _, err := c.Write(portalFrame(op, cfg.InputToken, body)); err != nil {
			t.Fatal(err)
		}
		status, r := portalResponse(t, c, op)
		if status != 0 {
			t.Fatalf("input %d: %v", status, r)
		}
	}
	send(portalOpen, nil)
	x.tool(t, "", "xdotool", "mousemove", "100", "100")
	send(portalMove, []byte{0, 20, 0, 30})
	deadline := time.Now().Add(time.Second)
	for {
		position := x.tool(t, "", "xdotool", "getmouselocation", "--shell")
		if strings.Contains(position, "X=120") && strings.Contains(position, "Y=130") {
			break
		}
		if time.Now().After(deadline) {
			t.Fatalf("position: %s", position)
		}
		time.Sleep(time.Millisecond)
	}
	send(portalKey, []byte{0, 64, 8, 0})
	keys := x.waitKeys(t, 2)
	if !strings.Contains(strings.Join(keys, " "), "Menu") {
		t.Fatalf("keys %v", keys)
	}
	send(portalButton, []byte{5, 2}) // scroll down: must not touch the held-button table
	send(portalButton, []byte{1, 1})
	c.Close()
	deadline = time.Now().Add(time.Second)
	for {
		srv.mu.Lock()
		active := srv.active != nil
		srv.mu.Unlock()
		if !active {
			break
		}
		if time.Now().After(deadline) {
			t.Fatal("disconnect did not end session")
		}
		time.Sleep(10 * time.Millisecond)
	}
	// A fresh session can acquire ownership after cleanup, not remain permanently busy.
	c, err = testTLSDial(t, ln.Addr().String())
	if err != nil {
		t.Fatal(err)
	}
	defer c.Close()
	send(portalOpen, nil)
	send(portalClose, nil)
}
