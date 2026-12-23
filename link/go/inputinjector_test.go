package main

import (
	"bytes"
	"os"
	"strings"
	"sync/atomic"
	"testing"
	"time"
)

func TestInputMotionCoalescingRealX11(t *testing.T) {
	x := startScratchX(t)
	cfg := defaultConfig()
	if err := cfg.set("input_allow", "127.0.0.1"); err != nil {
		t.Fatal(err)
	}
	cfg.InputToken = fixtureInputToken
	cfg.SessionDisplay = x.display
	server := newInputServer(newClipServer(&cfg, [32]byte{}, newDesktop(&cfg)))
	var writes atomic.Int32
	server.written = func(line string) {
		if strings.HasPrefix(line, "mousemove_relative ") {
			writes.Add(1)
		}
	}
	ln, err := testTLSListen(t)
	if err != nil {
		t.Fatal(err)
	}
	defer server.close()
	defer ln.Close()
	go server.serve(ln)
	c, err := testTLSDial(t, ln.Addr().String())
	if err != nil {
		t.Fatal(err)
	}
	defer c.Close()
	c.SetDeadline(time.Now().Add(10 * time.Second))
	c.Write(portalFrame(portalOpen, cfg.InputToken, nil))
	if status, result := portalResponse(t, c, portalOpen); status != clipOK {
		t.Fatalf("open: %d %v", status, result)
	}
	x.tool(t, "", "xdotool", "mousemove", "100", "100")
	var burst bytes.Buffer
	for n := 0; n < 50; n++ {
		burst.Write(portalFrame(portalMove, cfg.InputToken, []byte{0, 1, 0, 0}))
	}
	// The key must see the preceding relative movement, not overtake it.
	burst.Write(portalFrame(portalKey, cfg.InputToken, []byte{0, 1, 0, 0}))
	if _, err := c.Write(burst.Bytes()); err != nil {
		t.Fatal(err)
	}
	for n := 0; n < 50; n++ {
		if status, result := portalResponse(t, c, portalMove); status != clipOK {
			t.Fatalf("move: %d %v", status, result)
		}
	}
	if status, result := portalResponse(t, c, portalKey); status != clipOK {
		t.Fatalf("key: %d %v", status, result)
	}
	keys := x.waitKeys(t, 1)
	if keys[0] != "a" {
		t.Fatalf("key: %v", keys)
	}
	position := x.tool(t, "", "xdotool", "getmouselocation", "--shell")
	if !strings.Contains(position, "X=150\n") || !strings.Contains(position, "Y=100\n") {
		t.Fatalf("summed motion: %s", position)
	}
	x.mu.Lock()
	events := x.xevOut.String()
	x.mu.Unlock()
	if !strings.Contains(events, "root:(150,100)") {
		t.Fatalf("key overtook motion: %s", events)
	}
	if n := writes.Load(); n >= 25 {
		t.Fatalf("50 movements required %d injector writes", n)
	} else {
		t.Logf("50 relative MOVEs, pointer +50, %d injector writes; key observed final coordinates", n)
	}
}

// Heartbeats keep an otherwise quiet connection alive beyond the handshake and
// idle windows. Opt in to crossing the former five-minute session limit.
func TestInputSessionHeartbeatLivenessRealX11(t *testing.T) {
	x := startScratchX(t)
	cfg := defaultConfig()
	if err := cfg.set("input_allow", "127.0.0.1"); err != nil {
		t.Fatal(err)
	}
	cfg.InputToken = fixtureInputToken
	cfg.SessionDisplay = x.display
	server := newInputServer(newClipServer(&cfg, [32]byte{}, newDesktop(&cfg)))
	ln, err := testTLSListen(t)
	if err != nil {
		t.Fatal(err)
	}
	defer server.close()
	defer ln.Close()
	go server.serve(ln)
	c, err := testTLSDial(t, ln.Addr().String())
	if err != nil {
		t.Fatal(err)
	}
	defer c.Close()
	duration := 5400 * time.Millisecond
	if os.Getenv("VOICEPORTAL_INPUT_LONG_SESSION") == "1" {
		duration = 305 * time.Second
	}
	send := func(op byte, body []byte) {
		t.Helper()
		c.SetDeadline(time.Now().Add(2 * time.Second))
		if _, err := c.Write(portalFrame(op, cfg.InputToken, body)); err != nil {
			t.Fatal(err)
		}
		if status, result := portalResponse(t, c, op); status != clipOK {
			t.Fatalf("op %d: %d %v", op, status, result)
		}
	}
	send(portalOpen, nil)
	x.tool(t, "", "xdotool", "mousemove", "100", "100")
	for until := time.Now().Add(duration); time.Now().Before(until); {
		time.Sleep(900 * time.Millisecond)
		send(portalHeartbeat, nil)
	}
	send(portalMove, []byte{0, 7, 0, 0})
	send(portalMove, []byte{0, 3, 0, 0})
	position := x.tool(t, "", "xdotool", "getmouselocation", "--shell")
	if !strings.Contains(position, "X=110") {
		t.Fatalf("moves after the heartbeating idle period were lost: %s", position)
	}
	send(portalKey, []byte{0, 1, 0, 0})
	if keys := x.waitKeys(t, 1); keys[0] != "a" {
		t.Fatalf("key after the heartbeating idle period: %v", keys)
	}
}

func TestInputInjectorNeverRestartsRealX11(t *testing.T) {
	x := startScratchX(t)
	cfg := defaultConfig()
	cfg.SessionDisplay = x.display
	dt := newDesktop(&cfg)
	sess, err := dt.resolve()
	if err != nil {
		t.Fatal(err)
	}
	tool, ok := dt.look("xdotool")
	if !ok {
		t.Fatal("xdotool missing")
	}
	injector := &inputInjector{tool: tool, sess: sess}
	defer injector.close()
	if err := injector.run([]string{"key", "--delay", "0", "--clearmodifiers", "a"}); err != nil {
		t.Fatal(err)
	}
	x.waitKeys(t, 1)
	if err := injector.cmd.Process.Kill(); err != nil {
		t.Fatal(err)
	}
	select {
	case <-injector.done:
	case <-time.After(time.Second):
		t.Fatal("dead injector was not reaped")
	}
	if err := injector.run([]string{"key", "--delay", "0", "--clearmodifiers", "b"}); err == nil {
		t.Fatal("dead session started a replacement injector")
	}
	injector.close()
	if keys := x.keys(); strings.Join(keys, " ") != "a" {
		t.Fatalf("dead injector replayed keys: %v", keys)
	}
}
