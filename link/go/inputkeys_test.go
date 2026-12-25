package main

import (
	"encoding/binary"
	"io"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"strconv"
	"strings"
	"testing"
	"time"
)

type scratchInput struct {
	x      *scratchX
	server *inputServer
	conn   net.Conn
	token  string
}

func startScratchInput(t *testing.T) *scratchInput {
	t.Helper()
	x := startScratchX(t)
	cfg := defaultConfig()
	cfg.InputAllow = []string{"127.0.0.1"}
	cfg.InputToken = fixtureInputToken
	cfg.SessionDisplay = x.display
	cfg.InputActions = map[string][]string{"fail": {"/bin/false"}}
	server := newInputServer(newClipServer(&cfg, [32]byte{}, newDesktop(&cfg)))
	ln, err := testTLSListen(t)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { ln.Close(); server.close() })
	go server.serve(ln)
	conn, err := testTLSDial(t, ln.Addr().String())
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { conn.Close() })
	input := &scratchInput{x: x, server: server, conn: conn, token: cfg.InputToken}
	input.send(t, portalOpen, nil, clipOK)
	return input
}

func (s *scratchInput) send(t *testing.T, op byte, data []byte, want byte) {
	t.Helper()
	s.conn.SetDeadline(time.Now().Add(5 * time.Second))
	if _, err := s.conn.Write(portalFrame(op, s.token, data)); err != nil {
		t.Fatal(err)
	}
	if status, _ := portalResponse(t, s.conn, op); status != want {
		t.Fatalf("op %d status %d; want %d", op, status, want)
	}
}

func inputTestKey(t *testing.T, name string) int {
	t.Helper()
	for id, keysym := range portalKeys {
		if keysym == name {
			return id
		}
	}
	t.Fatalf("missing catalog key %s", name)
	return 0
}

func (s *scratchInput) key(t *testing.T, name string, mods, action byte) {
	t.Helper()
	var data [4]byte
	binary.BigEndian.PutUint16(data[:2], uint16(inputTestKey(t, name)))
	data[2], data[3] = mods, action
	s.send(t, portalKey, data[:], clipOK)
}

type observedInputKey struct {
	name  string
	down  bool
	state uint64
}

var inputStateRe = regexp.MustCompile(`state (0x[0-9a-f]+)`)

func observedInputKeys(x *scratchX) []observedInputKey {
	x.mu.Lock()
	text := x.xevOut.String()
	x.mu.Unlock()
	var events []observedInputKey
	for _, block := range strings.Split(text, "\n\n") {
		down := strings.Contains(block, "KeyPress event")
		if !down && !strings.Contains(block, "KeyRelease event") {
			continue
		}
		name, state := keysymRe.FindStringSubmatch(block), inputStateRe.FindStringSubmatch(block)
		if name != nil && state != nil {
			value, _ := strconv.ParseUint(state[1], 0, 64)
			events = append(events, observedInputKey{name[1], down, value})
		}
	}
	return events
}

func waitInputKey(t *testing.T, x *scratchX, name string) []observedInputKey {
	t.Helper()
	until := time.Now().Add(5 * time.Second)
	for time.Now().Before(until) {
		events := observedInputKeys(x)
		for _, event := range events {
			if event.down && strings.EqualFold(event.name, name) {
				return events
			}
		}
		time.Sleep(5 * time.Millisecond)
	}
	t.Fatalf("missing X KeyPress for %s", name)
	return nil
}

func requireInputState(t *testing.T, events []observedInputKey, name string, want uint64) {
	t.Helper()
	for index := len(events) - 1; index >= 0; index-- {
		event := events[index]
		if event.down && strings.EqualFold(event.name, name) {
			if event.state != want {
				t.Fatalf("%s state %#x; want %#x", name, event.state, want)
			}
			return
		}
	}
	t.Fatalf("missing X KeyPress for %s", name)
}

func TestInputHeldKeysAndModifierOwnershipRealX11(t *testing.T) {
	s := startScratchInput(t)
	s.key(t, "Control_L", 0, inputKeyPress)
	s.key(t, "a", 1, inputKeyPress)
	s.key(t, "b", 1, inputKeyPress)
	s.key(t, "a", 0, inputKeyRelease)
	s.key(t, "c", 0, inputKeyTap)
	s.key(t, "Control_L", 0, inputKeyRelease)
	s.key(t, "d", 0, inputKeyTap)
	s.key(t, "b", 0, inputKeyRelease)
	s.key(t, "e", 0, inputKeyTap)
	events := waitInputKey(t, s.x, "e")
	requireInputState(t, events, "c", 4)
	requireInputState(t, events, "d", 4)
	requireInputState(t, events, "e", 0)

	s.x.clear()
	s.key(t, "Control_R", 0, inputKeyPress)
	// Literal text clears and restores physical modifier sides, not aliases.
	s.send(t, portalText, []byte("x"), clipOK)
	s.key(t, "f", 0, inputKeyTap)
	s.key(t, "Control_R", 0, inputKeyRelease)
	s.key(t, "g", 0, inputKeyTap)
	events = waitInputKey(t, s.x, "g")
	requireInputState(t, events, "x", 0)
	requireInputState(t, events, "f", 4)
	requireInputState(t, events, "g", 0)
	for _, event := range events {
		if event.down && event.name == "Control_L" {
			t.Fatal("physical right Ctrl also pressed left Ctrl")
		}
	}

	s.x.clear()
	s.key(t, "Shift_L", 0, inputKeyPress)
	s.key(t, "colon", 0, inputKeyTap)
	s.key(t, "h", 0, inputKeyTap)
	s.key(t, "Shift_L", 0, inputKeyRelease)
	s.key(t, "i", 0, inputKeyTap)
	events = waitInputKey(t, s.x, "i")
	requireInputState(t, events, "colon", 1)
	requireInputState(t, events, "h", 1)
	requireInputState(t, events, "i", 0)
	s.send(t, portalClose, nil, clipOK)
}

func (s *scratchInput) waitClosed(t *testing.T) {
	t.Helper()
	until := time.Now().Add(7 * time.Second)
	for time.Now().Before(until) {
		s.server.mu.Lock()
		active := s.server.active != nil
		s.server.mu.Unlock()
		if !active {
			return
		}
		time.Sleep(5 * time.Millisecond)
	}
	t.Fatal("input session did not close and release ownership")
}

func TestInputHeldKeysReleaseOnSessionExitRealX11(t *testing.T) {
	for _, cause := range []string{"close", "disconnect", "idle", "protocol", "text", "action"} {
		t.Run(cause, func(t *testing.T) {
			s := startScratchInput(t)
			s.key(t, "a", 1, inputKeyPress)
			switch cause {
			case "close":
				s.send(t, portalClose, nil, clipOK)
			case "disconnect":
				s.conn.Close()
			case "protocol":
				s.send(t, portalKey, []byte{0, 0, 0, 0}, clipMalformed)
			case "text":
				s.send(t, portalText, []byte("a"), clipSetFailed)
			case "action":
				s.send(t, portalAction, []byte("fail"), clipSetFailed)
			}
			s.waitClosed(t)
			// This is after teardown; the probe must see neither Ctrl nor a held.
			s.x.tool(t, "", "xdotool", "key", "--delay", "0", "z")
			events := waitInputKey(t, s.x, "z")
			requireInputState(t, events, "z", 0)
			var releasedKey, releasedCtrl bool
			for _, event := range events {
				if !event.down {
					releasedKey = releasedKey || event.name == "a"
					releasedCtrl = releasedCtrl || event.name == "Control_L"
				}
			}
			if !releasedKey || !releasedCtrl {
				t.Fatal("teardown did not release the held key and its modifier")
			}
		})
	}
}

// sessionInjector finds this test process's persistent "xdotool -" child.
func sessionInjector(t *testing.T) *os.Process {
	t.Helper()
	tasks, _ := filepath.Glob("/proc/self/task/*/children")
	for _, task := range tasks {
		children, _ := os.ReadFile(task)
		for _, field := range strings.Fields(string(children)) {
			pid, _ := strconv.Atoi(field)
			injector, _ := os.FindProcess(pid) // Before the check, so that both mean the same process.
			cmdline, _ := os.ReadFile("/proc/" + field + "/cmdline")
			if args := strings.Split(strings.TrimRight(string(cmdline), "\x00"), "\x00"); len(args) == 2 &&
				filepath.Base(args[0]) == "xdotool" && args[1] == "-" {
				return injector
			}
		}
	}
	t.Fatal("persistent xdotool child not found")
	return nil
}

func TestInputSessionEndsWhenInjectorDiesRealX11(t *testing.T) {
	s := startScratchInput(t)
	s.key(t, "Control_L", 0, inputKeyPress)
	if err := sessionInjector(t).Kill(); err != nil {
		t.Fatal(err)
	}
	// Keep heartbeating like the phone: a live connection must not pin a dead injector's keys.
	stop := make(chan struct{})
	defer close(stop)
	go io.Copy(io.Discard, s.conn)
	go func() {
		for {
			select {
			case <-stop:
				return
			case <-time.After(300 * time.Millisecond):
				s.conn.SetWriteDeadline(time.Now().Add(time.Second))
				if _, err := s.conn.Write(portalFrame(portalHeartbeat, s.token, nil)); err != nil {
					return
				}
			}
		}
	}()
	s.waitClosed(t)
	s.x.tool(t, "", "xdotool", "key", "--delay", "0", "z")
	requireInputState(t, waitInputKey(t, s.x, "z"), "z", 0)
}

func TestInputHeldKeysReleaseAfterInjectorDeathRealX11(t *testing.T) {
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
	if err := injector.start(); err != nil {
		t.Fatal(err)
	}
	for _, name := range []string{"Control_R", "Shift_L", "a"} {
		if err := injector.key(inputKey{id: inputTestKey(t, name), action: inputKeyPress}); err != nil {
			t.Fatal(err)
		}
	}
	if err := injector.cmd.Process.Kill(); err != nil {
		t.Fatal(err)
	}
	select {
	case <-injector.done:
	case <-time.After(time.Second):
		t.Fatal("dead injector was not reaped")
	}
	if err := injector.cleanup(&[4]bool{}); err != nil {
		t.Fatal(err)
	}
	if injector.cmd != nil {
		t.Fatal("crash cleanup started a replacement persistent input session")
	}
	x.tool(t, "", "xdotool", "key", "--delay", "0", "z")
	events := waitInputKey(t, x, "z")
	requireInputState(t, events, "z", 0)
	for _, name := range []string{"Control_R", "Shift_L", "a"} {
		released := false
		for _, event := range events {
			released = released || !event.down && strings.EqualFold(event.name, name)
		}
		if !released {
			t.Fatalf("crash cleanup did not release %s", name)
		}
	}
}

func TestInputWheelTargetsPointerAfterTextRealX11(t *testing.T) {
	s := startScratchInput(t)
	wheel := &scratchX{display: s.x.display}
	wheel.xev = exec.Command("xev", "-display", wheel.display, "-name", "vp-input-wheel", "-geometry", "200x200+400+100", "-event", "button")
	wheel.xev.Stdout = syncWriter{wheel}
	if err := wheel.xev.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { wheel.xev.Process.Kill(); wheel.xev.Wait() })
	s.x.tool(t, "", "xdotool", "search", "--sync", "--name", "vp-input-wheel")
	s.x.focus(t, "^Event Tester$")
	s.x.tool(t, "", "xdotool", "mousemove", "450", "150")
	s.send(t, portalText, []byte("x"), clipOK)
	for button := byte(4); button <= 7; button++ {
		s.send(t, portalButton, []byte{button, 2}, clipOK)
	}
	s.key(t, "a", 0, inputKeyTap) // barrier after the four wheel clicks
	waitInputKey(t, s.x, "a")     // keyboard focus must not follow the pointer stack
	until := time.Now().Add(5 * time.Second)
	for time.Now().Before(until) {
		wheel.mu.Lock()
		text := wheel.xevOut.String()
		wheel.mu.Unlock()
		if strings.Count(text, "ButtonRelease event") < 4 {
			time.Sleep(5 * time.Millisecond)
			continue
		}
		for button := 4; button <= 7; button++ {
			var press, release int
			for _, block := range strings.Split(text, "\n\n") {
				if !strings.Contains(block, "button "+strconv.Itoa(button)+",") {
					continue
				}
				if !strings.Contains(block, "synthetic NO") || !strings.Contains(block, "root:(450,150)") {
					t.Fatalf("wheel was not a real pointer-target X event: %s", block)
				}
				if strings.Contains(block, "ButtonPress event") {
					press++
				}
				if strings.Contains(block, "ButtonRelease event") {
					release++
				}
			}
			if press != 1 || release != 1 {
				t.Fatalf("wheel %d delivered %d presses and %d releases", button, press, release)
			}
		}
		s.send(t, portalClose, nil, clipOK)
		return
	}
	t.Fatal("wheel events did not reach the window under the pointer")
}

func TestInputUnmappedTapCannotDisturbHeldKeysRealX11(t *testing.T) {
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
	defer func() {
		if err := injector.cleanup(&[4]bool{}); err != nil {
			t.Error(err)
		}
	}()
	if err := injector.start(); err != nil {
		t.Fatal(err)
	}
	unmapped := 0
	for id, mapping := range injector.keyboard.mapping {
		if mapping.code == 0 && mapping.fallback != 0 {
			unmapped = id
			break
		}
	}
	if unmapped == 0 {
		t.Skip("private keymap contains every catalog key")
	}
	if err := injector.key(inputKey{id: unmapped, action: inputKeyPress}); err == nil {
		t.Fatal("unmapped press was not rejected")
	}
	ctrl := inputTestKey(t, "Control_L")
	if err := injector.key(inputKey{id: ctrl, action: inputKeyPress}); err != nil {
		t.Fatal(err)
	}
	if err := injector.key(inputKey{id: unmapped, action: inputKeyTap}); err == nil {
		t.Fatal("symbolic tap was allowed to disturb an owned modifier")
	}
	if err := injector.key(inputKey{id: inputTestKey(t, "a"), action: inputKeyTap}); err != nil {
		t.Fatal(err)
	}
	requireInputState(t, waitInputKey(t, x, "a"), "a", 4)
	if err := injector.key(inputKey{id: ctrl, action: inputKeyRelease}); err != nil {
		t.Fatal(err)
	}
	if err := injector.key(inputKey{id: unmapped, action: inputKeyTap}); err != nil {
		t.Fatal(err)
	}
	waitInputKey(t, x, portalKeys[unmapped])
}
