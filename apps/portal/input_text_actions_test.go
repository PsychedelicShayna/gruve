package main

import (
	"bytes"
	"encoding/binary"
	"encoding/json"
	"fmt"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func TestInputVariableBodiesAuthenticateBeforeRead(t *testing.T) {
	token, _ := tokenField("secret")
	for _, op := range []byte{portalText, portalAction} {
		frame := portalFrame(op, "wrong", []byte("stt"))
		r := bytes.NewReader(frame)
		if _, status := readPortal(r, token); status != clipAuth || r.Len() != 3 {
			t.Fatalf("op %d read unauthenticated body: status=%d remaining=%d", op, status, r.Len())
		}
		frame = portalFrame(op, "secret", nil)
		binary.BigEndian.PutUint32(frame[8:12], 1<<30)
		if _, status := readPortal(bytes.NewReader(frame), token); status != clipTooLarge {
			t.Fatalf("op %d oversized body: %d", op, status)
		}
	}
}

func TestInputVariableBodyBoundaries(t *testing.T) {
	token, _ := tokenField("secret")
	for _, tc := range []struct {
		name   string
		op     byte
		body   []byte
		status byte
	}{
		{"empty text", portalText, nil, clipOK},
		{"unicode", portalText, []byte("café 世界 😀\n\t\"'$HOME`id`"), clipOK},
		{"text limit", portalText, bytes.Repeat([]byte("é"), maxInputText/2), clipOK},
		{"text oversized", portalText, bytes.Repeat([]byte("x"), maxInputText+1), clipTooLarge},
		{"NUL", portalText, []byte{'a', 0, 'b'}, clipMalformed},
		{"invalid UTF8", portalText, []byte{0xc0, 0x80}, clipMalformed},
		{"empty action", portalAction, nil, clipMalformed},
		{"action limit", portalAction, bytes.Repeat([]byte("a"), maxInputActionName), clipOK},
		{"action oversized", portalAction, bytes.Repeat([]byte("a"), maxInputActionName+1), clipTooLarge},
		{"action shell", portalAction, []byte("stt;id"), clipMalformed},
		{"action path", portalAction, []byte("/bin/sh"), clipMalformed},
		{"action unicode", portalAction, []byte("café"), clipMalformed},
	} {
		t.Run(tc.name, func(t *testing.T) {
			q, status := readPortal(bytes.NewReader(portalFrame(tc.op, "secret", tc.body)), token)
			if status != tc.status || (status == clipOK && !bytes.Equal(q.body, tc.body)) {
				t.Fatalf("status=%d want %d", status, tc.status)
			}
		})
	}
	frame := portalFrame(portalText, "secret", []byte("abc"))
	if _, status := readPortal(bytes.NewReader(frame[:len(frame)-1]), token); status != clipMalformed {
		t.Fatal("truncated text accepted")
	}
}

func TestInputActionConfigurationAndHealth(t *testing.T) {
	for _, tc := range []struct{ key, value string }{
		{"input_action.", `["/bin/true"]`},
		{"input_action.bad;name", `["/bin/true"]`},
		{"input_action.run", `[]`},
		{"input_action.run", `null`},
		{"input_action.run", `["relative"]`},
		{"input_action.run", `["/bin/true", 1]`},
		{"input_action.run", `["/bin/true", "\u0000"]`},
		{"input_action.run", `"/bin/true"`},
	} {
		cfg := defaultConfig()
		if err := cfg.set(tc.key, tc.value); err == nil {
			t.Fatalf("accepted invalid action config %s", tc.key)
		}
	}
	path := filepath.Join(t.TempDir(), "config")
	if err := os.WriteFile(path, []byte("input_action.stt=[\"/absolute/program\",\"literal;$(id) # argument\"]\ninput_action.copy=[\"/bin/true\"]\n"), 0600); err != nil {
		t.Fatal(err)
	}
	cfg, err := loadConfig(path)
	if err != nil || cfg.InputActions["stt"][1] != "literal;$(id) # argument" {
		t.Fatalf("literal argv config: %v", err)
	}
	h := newHealth(&cfg).snapshot(&net.TCPAddr{IP: net.IPv4(127, 0, 0, 1), Port: 1234}, portalRequest{})
	input := h["input"].(map[string]any)
	if names := input["actions"].([]string); strings.Join(names, ",") != "copy,stt" {
		t.Fatalf("action discovery: %v", names)
	}
	body, _ := json.Marshal(input)
	if bytes.Contains(body, []byte("absolute")) || bytes.Contains(body, []byte("literal")) {
		t.Fatal("health disclosed operator argv")
	}
}

func waitInputFile(t *testing.T, path string, want []byte) {
	t.Helper()
	until := time.Now().Add(5 * time.Second)
	for time.Now().Before(until) {
		got, err := os.ReadFile(path)
		if err == nil && bytes.Equal(got, want) {
			return
		}
		time.Sleep(20 * time.Millisecond)
	}
	got, err := os.ReadFile(path)
	t.Fatalf("consumer file mismatch: got %q want %q (%v)", got, want, err)
}

func TestInputTextAndNamedActionsRealX11(t *testing.T) {
	x := startScratchX(t)
	if _, ok := lookTool("xterm"); !ok {
		t.Skip("xterm not installed")
	}
	dir := t.TempDir()
	out, ready := filepath.Join(dir, "received"), filepath.Join(dir, "ready")
	term := exec.Command("xterm", "-display", x.display, "-u8", "-T", "vp-input-text", "-e", "sh", "-c", `stty raw -echo icrnl; : > "$2"; exec cat > "$1"`, "consumer", out, ready)
	term.Env = []string{"PATH=" + os.Getenv("PATH"), "HOME=" + dir, "DISPLAY=" + x.display, "LC_ALL=C.UTF-8"}
	if err := term.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { term.Process.Kill(); term.Wait() })
	x.focus(t, "vp-input-text")
	waitInputFile(t, ready, nil)
	cfg := defaultConfig()
	cfg.InputToken = fixtureInputToken
	cfg.SessionDisplay = x.display
	cfg.InputAllow = []string{"127.0.0.1"}
	sh, err := exec.LookPath("sh")
	if err != nil {
		t.Fatal(err)
	}
	actionOut, sentinel := filepath.Join(dir, "action"), filepath.Join(dir, "must-not-exist")
	literal := "$(touch " + sentinel + "); 'quoted'"
	cfg.InputActions = map[string][]string{
		"capture": {sh, "-c", `printf '%s\n%s' "$DISPLAY" "$1" > "$2"`, "action", literal, actionOut},
		"failure": {sh, "-c", "printf secret; printf secret >&2; exit 42"},
	}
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
	send := func(op byte, body []byte, want byte) map[string]any {
		t.Helper()
		deadline := 5 * time.Second
		if op == portalText {
			deadline += time.Duration(len(body)) * 20 * time.Millisecond
		}
		c.SetDeadline(time.Now().Add(deadline))
		if _, err := c.Write(portalFrame(op, cfg.InputToken, body)); err != nil {
			t.Fatal(err)
		}
		status, result := portalResponse(t, c, op)
		if status != want {
			t.Fatalf("op %d status %d want %d", op, status, want)
		}
		return result
	}
	send(portalOpen, nil, clipOK)
	first := "café 世界 😀\n\t\"quotes\" 'single'\nexec touch " + sentinel + "\n$(touch " + sentinel + ")\n"
	send(portalText, []byte(first), clipOK)
	// Reusing the session file must not overwrite data still being consumed.
	second := "second\n"
	send(portalText, []byte(second), clipOK)
	send(portalKey, []byte{0, 69, 0, 0}, clipOK)
	send(portalKey, []byte{0, 70, 0, 0}, clipOK)
	send(portalAction, []byte("not-configured"), clipMalformed)
	send(portalAction, []byte("capture"), clipOK)
	waitInputFile(t, out, []byte(first+second+"/|"))
	waitInputFile(t, actionOut, []byte(x.display+"\n"+literal))
	if _, err := os.Stat(sentinel); !os.IsNotExist(err) {
		t.Fatal("command-shaped text or literal action argv executed")
	}
	result := send(portalAction, []byte("failure"), clipSetFailed)
	if strings.Contains(fmt.Sprint(result), "secret") {
		t.Fatal("action output leaked into response")
	}
}

func TestInputTextUsesOneOwnedFileAndProcessRealX11(t *testing.T) {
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
	i := &inputInjector{tool: tool, sess: sess}
	defer i.close()
	if err := i.typeText([]byte("a")); err != nil {
		t.Fatal(err)
	}
	pid, name := i.cmd.Process.Pid, i.text.Name()
	info, err := os.Stat(name)
	if err != nil || info.Mode().Perm() != 0600 || info.Size() != 0 {
		t.Fatalf("owned text file not private/cleared: %v", err)
	}
	if err := i.typeText([]byte("b")); err != nil {
		t.Fatal(err)
	}
	if err := i.run([]string{"key", "--delay", "0", "--clearmodifiers", "c"}); err != nil {
		t.Fatal(err)
	}
	if err := i.barrier(); err != nil {
		t.Fatal(err)
	}
	if i.cmd.Process.Pid != pid || i.text.Name() != name {
		t.Fatal("input session replaced its process or owned text file")
	}
	if keys := x.waitKeys(t, 3); strings.Join(keys, " ") != "a b c" {
		t.Fatalf("ordered consumer keys: %v", keys)
	}
	i.close()
	if _, err := os.Stat(name); !os.IsNotExist(err) {
		t.Fatal("session text file survived close")
	}
}
