package main

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"io"
	"net"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"sync"
	"testing"
	"time"
)

// fakeProbe describes a machine: env vars plus the sockets and files on disk.
func fakeProbe(env map[string]string, sockets []string, files ...string) probe {
	has := func(set []string, p string) bool {
		for _, s := range set {
			if s == p {
				return true
			}
		}
		return false
	}
	return probe{
		env:  env,
		home: "/home/u",
		glob: func(pat string) []string {
			var out []string
			for _, s := range append(append([]string{}, sockets...), files...) {
				if ok, _ := filepath.Match(pat, s); ok {
					out = append(out, s)
				}
			}
			return out
		},
		isSocket: func(p string) bool { return has(sockets, p) },
		exists:   func(p string) bool { return has(files, p) },
	}
}

func TestDetectSession(t *testing.T) {
	run := "/run/user/1000"
	cases := []struct {
		name    string
		env     map[string]string
		sockets []string
		files   []string
		cfg     func(*config)
		kind    sessionKind
		want    map[string]string
		errPart string
	}{
		{
			name:    "x11 from env",
			env:     map[string]string{"XDG_SESSION_TYPE": "x11", "DISPLAY": ":0", "XAUTHORITY": "/home/u/.Xauthority", "XDG_RUNTIME_DIR": run},
			sockets: []string{"/tmp/.X11-unix/X0"},
			kind:    sessX11,
			want:    map[string]string{"DISPLAY": ":0", "XAUTHORITY": "/home/u/.Xauthority"},
		},
		{
			name:    "systemd unit with empty env finds the X socket and ~/.Xauthority",
			env:     map[string]string{"XDG_RUNTIME_DIR": run},
			sockets: []string{"/tmp/.X11-unix/X1"},
			files:   []string{"/home/u/.Xauthority"},
			kind:    sessX11,
			want:    map[string]string{"DISPLAY": ":1", "XAUTHORITY": "/home/u/.Xauthority"},
		},
		{
			name:    "stale DISPLAY falls back to the live socket",
			env:     map[string]string{"DISPLAY": ":5", "XDG_RUNTIME_DIR": run},
			sockets: []string{"/tmp/.X11-unix/X0"},
			kind:    sessX11,
			want:    map[string]string{"DISPLAY": ":0"},
		},
		{
			name:    "wayland from env",
			env:     map[string]string{"XDG_SESSION_TYPE": "wayland", "WAYLAND_DISPLAY": "wayland-0", "XDG_RUNTIME_DIR": run},
			sockets: []string{run + "/wayland-0"},
			kind:    sessWayland,
			want:    map[string]string{"WAYLAND_DISPLAY": "wayland-0", "XDG_RUNTIME_DIR": run},
		},
		{
			name:    "wayland socket found without WAYLAND_DISPLAY, lock file ignored",
			env:     map[string]string{"XDG_RUNTIME_DIR": run},
			sockets: []string{run + "/wayland-1"},
			files:   []string{run + "/wayland-1.lock"},
			kind:    sessWayland,
			want:    map[string]string{"WAYLAND_DISPLAY": "wayland-1", "XDG_RUNTIME_DIR": run},
		},
		{
			name:    "wayland session with XWayland present prefers wayland",
			env:     map[string]string{"XDG_SESSION_TYPE": "wayland", "DISPLAY": ":0", "WAYLAND_DISPLAY": "wayland-0", "XDG_RUNTIME_DIR": run},
			sockets: []string{"/tmp/.X11-unix/X0", run + "/wayland-0"},
			kind:    sessWayland,
			want:    map[string]string{"WAYLAND_DISPLAY": "wayland-0"},
		},
		{
			name:    "x11 session with a wayland socket lying around prefers x11",
			env:     map[string]string{"XDG_SESSION_TYPE": "x11", "DISPLAY": ":0", "XDG_RUNTIME_DIR": run},
			sockets: []string{"/tmp/.X11-unix/X0", run + "/wayland-0"},
			kind:    sessX11,
			want:    map[string]string{"DISPLAY": ":0"},
		},
		{
			name:    "wayland session but only X available uses XWayland",
			env:     map[string]string{"XDG_SESSION_TYPE": "wayland", "DISPLAY": ":0", "XDG_RUNTIME_DIR": run},
			sockets: []string{"/tmp/.X11-unix/X0"},
			kind:    sessX11,
			want:    map[string]string{"DISPLAY": ":0"},
		},
		{
			name:    "xwayland auth file in the runtime dir",
			env:     map[string]string{"DISPLAY": ":0", "XDG_RUNTIME_DIR": run},
			sockets: []string{"/tmp/.X11-unix/X0"},
			files:   []string{run + "/.mutter-Xwaylandauth.ABC123"},
			kind:    sessX11,
			want:    map[string]string{"DISPLAY": ":0", "XAUTHORITY": run + "/.mutter-Xwaylandauth.ABC123"},
		},
		{
			name:    "config display override beats the environment",
			env:     map[string]string{"XDG_SESSION_TYPE": "wayland", "DISPLAY": ":0", "WAYLAND_DISPLAY": "wayland-0", "XDG_RUNTIME_DIR": run},
			sockets: []string{"/tmp/.X11-unix/X0", "/tmp/.X11-unix/X99", run + "/wayland-0"},
			cfg:     func(c *config) { c.SessionDisplay = ":99"; c.SessionXauthority = "/x/auth" },
			kind:    sessX11,
			want:    map[string]string{"DISPLAY": ":99", "XAUTHORITY": "/x/auth"},
		},
		{
			name:    "config wayland override",
			env:     map[string]string{"XDG_SESSION_TYPE": "x11", "DISPLAY": ":0", "XDG_RUNTIME_DIR": run},
			sockets: []string{"/tmp/.X11-unix/X0", run + "/wayland-7"},
			cfg:     func(c *config) { c.SessionWayland = "wayland-7" },
			kind:    sessWayland,
			want:    map[string]string{"WAYLAND_DISPLAY": "wayland-7"},
		},
		{
			name:    "nothing graphical",
			env:     map[string]string{"XDG_RUNTIME_DIR": run},
			errPart: "no graphical session found",
		},
	}
	for _, c := range cases {
		cfg := defaultConfig()
		if c.cfg != nil {
			c.cfg(&cfg)
		}
		s, err := detectSession(fakeProbe(c.env, c.sockets, c.files...), &cfg)
		if c.errPart != "" {
			if err == nil || !strings.Contains(err.Error(), c.errPart) {
				t.Errorf("%s: err = %v", c.name, err)
			}
			continue
		}
		if err != nil {
			t.Errorf("%s: %v", c.name, err)
			continue
		}
		if s.kind != c.kind {
			t.Errorf("%s: kind = %s, want %s", c.name, s.kind, c.kind)
		}
		for k, v := range c.want {
			if s.env[k] != v {
				t.Errorf("%s: env[%s] = %q, want %q", c.name, k, s.env[k], v)
			}
		}
	}
}

func lookIn(have ...string) func(string) (string, bool) {
	return func(n string) (string, bool) {
		for _, h := range have {
			if h == n {
				return "/bin/" + n, true
			}
		}
		return "", false
	}
}

func TestPasteCommands(t *testing.T) {
	x := lookIn("xdotool")
	w := lookIn("wtype")
	cases := []struct {
		kind  sessionKind
		m     pasteMethod
		look  func(string) (string, bool)
		argv  []string
		stdin bool
	}{
		{sessX11, pasteCtrlV, x, []string{"/bin/xdotool", "key", "--clearmodifiers", "ctrl+v"}, false},
		{sessX11, pasteCtrlShiftV, x, []string{"/bin/xdotool", "key", "--clearmodifiers", "ctrl+shift+v"}, false},
		{sessX11, pasteCtrlInsert, x, []string{"/bin/xdotool", "key", "--clearmodifiers", "ctrl+Insert"}, false},
		{sessX11, pastePlainP, x, []string{"/bin/xdotool", "key", "--clearmodifiers", "p"}, false},
		{sessX11, pasteType, x, []string{"/bin/xdotool", "type", "--clearmodifiers", "--delay", "2", "--file", "-"}, true},
		{sessWayland, pasteCtrlV, w, []string{"/bin/wtype", "-M", "ctrl", "-k", "v", "-m", "ctrl"}, false},
		{sessWayland, pasteCtrlShiftV, w, []string{"/bin/wtype", "-M", "ctrl", "-M", "shift", "-k", "v", "-m", "shift", "-m", "ctrl"}, false},
		{sessWayland, pasteCtrlInsert, w, []string{"/bin/wtype", "-M", "ctrl", "-k", "Insert", "-m", "ctrl"}, false},
		{sessWayland, pastePlainP, w, []string{"/bin/wtype", "-k", "p"}, false},
		{sessWayland, pasteType, w, []string{"/bin/wtype", "-"}, true},
	}
	for _, c := range cases {
		got, err := pasteCommand(c.kind, c.m, c.look)
		if err != nil || !reflect.DeepEqual(got.argv, c.argv) || got.stdin != c.stdin {
			t.Errorf("%s/%s: %v %v", c.kind, c.m, got, err)
		}
	}
	// The pasted text must never reach argv: only stdin carries it.
	for _, k := range []sessionKind{sessX11, sessWayland} {
		look := lookIn("xdotool", "wtype", "xclip", "wl-copy")
		c, _ := pasteCommand(k, pasteType, look)
		if !c.stdin {
			t.Errorf("%s type must use stdin", k)
		}
	}
	if _, err := pasteCommand(sessX11, pasteNone, x); err == nil {
		t.Error("none has no key action")
	}
}

func TestMissingToolsNamed(t *testing.T) {
	_, err := pasteCommand(sessX11, pasteCtrlV, lookIn())
	if err == nil || !strings.Contains(err.Error(), "xdotool") {
		t.Errorf("x11 paste: %v", err)
	}
	_, err = pasteCommand(sessWayland, pasteCtrlV, lookIn("xdotool"))
	if err == nil || !strings.Contains(err.Error(), "wtype") {
		t.Errorf("wayland paste: %v", err)
	}
	_, err = copyCommand(sessX11, lookIn("xdotool"))
	if err == nil || !strings.Contains(err.Error(), "xclip") || !strings.Contains(err.Error(), "xsel") {
		t.Errorf("x11 copy: %v", err)
	}
	_, err = copyCommand(sessWayland, lookIn())
	if err == nil || !strings.Contains(err.Error(), "wl-copy") {
		t.Errorf("wayland copy: %v", err)
	}
	// xsel is the fallback when xclip is absent.
	c, err := copyCommand(sessX11, lookIn("xsel"))
	if err != nil || c.argv[0] != "/bin/xsel" {
		t.Errorf("xsel fallback: %v %v", c, err)
	}
}

type call struct {
	argv  []string
	env   map[string]string
	stdin string
}

// fakeDesktop records commands instead of running them.
func fakeDesktop(cfg *config, tools ...string) (*desktop, *[]call, *bytes.Buffer) {
	var calls []call
	var log bytes.Buffer
	var mu sync.Mutex
	d := &desktop{
		cfg:  cfg,
		look: lookIn(tools...),
		probe: func() probe {
			return fakeProbe(map[string]string{"XDG_SESSION_TYPE": "x11", "DISPLAY": ":0", "XDG_RUNTIME_DIR": "/run/user/1000"},
				[]string{"/tmp/.X11-unix/X0"})
		},
		logf: func(f string, a ...any) { mu.Lock(); fmt.Fprintf(&log, f+"\n", a...); mu.Unlock() },
	}
	d.run = func(_ context.Context, c command, env map[string]string, text []byte) ([]byte, error) {
		mu.Lock()
		calls = append(calls, call{c.argv, env, string(text)})
		mu.Unlock()
		return nil, nil
	}
	return d, &calls, &log
}

func serverFor(cfg *config, d *desktop, token string) *clipServer {
	s := newClipServer(cfg, tok(token), d)
	s.logf = d.logf
	return s
}

func frameBytes(t *testing.T, m pasteMethod, token, text string) []byte {
	t.Helper()
	b, err := encodeClipFrame(m, tok(token), []byte(text))
	if err != nil {
		t.Fatal(err)
	}
	return b
}

func TestServerProcess(t *testing.T) {
	cfg := defaultConfig()
	cfg.Token = "tok"
	d, calls, _ := fakeDesktop(&cfg, "xclip", "xdotool")
	s := serverFor(&cfg, d, "tok")

	// Default method comes from the config; the text is copied before pasting.
	cfg.PasteMethod = pasteCtrlShiftV
	if st, _ := s.process(bytes.NewReader(frameBytes(t, pasteDefault, "tok", "héllo"))); st != clipOK {
		t.Fatalf("status %d", st)
	}
	want := []call{
		{[]string{"/bin/xclip", "-selection", "clipboard", "-in"}, map[string]string{"DISPLAY": ":0"}, "héllo"},
		{[]string{"/bin/xdotool", "key", "--clearmodifiers", "ctrl+shift+v"}, map[string]string{"DISPLAY": ":0"}, ""},
	}
	if !reflect.DeepEqual(*calls, want) {
		t.Errorf("calls = %+v", *calls)
	}

	// An explicit method in the request overrides the config.
	*calls = nil
	s.process(bytes.NewReader(frameBytes(t, pastePlainP, "tok", "x")))
	if len(*calls) != 2 || (*calls)[1].argv[len((*calls)[1].argv)-1] != "p" {
		t.Errorf("explicit method: %+v", *calls)
	}

	// type feeds the text on stdin.
	*calls = nil
	s.process(bytes.NewReader(frameBytes(t, pasteType, "tok", "$(rm -rf ~) --file")))
	if len(*calls) != 2 || (*calls)[1].stdin != "$(rm -rf ~) --file" || strings.Contains(strings.Join((*calls)[1].argv, " "), "$(") {
		t.Errorf("type: %+v", *calls)
	}

	// none sets the clipboard and presses nothing.
	*calls = nil
	if st, _ := s.process(bytes.NewReader(frameBytes(t, pasteNone, "tok", "x"))); st != clipOK || len(*calls) != 1 {
		t.Errorf("none: status %d, %+v", st, *calls)
	}
}

func TestServerRejectsBeforeActing(t *testing.T) {
	cfg := defaultConfig()
	cfg.Token = "tok"
	d, calls, _ := fakeDesktop(&cfg, "xclip", "xdotool")
	s := serverFor(&cfg, d, "tok")

	good := frameBytes(t, pasteCtrlV, "tok", "hello")
	bad := func(mut func(b []byte) []byte) []byte { return mut(append([]byte{}, good...)) }
	cases := []struct {
		name string
		in   []byte
		want byte
	}{
		{"wrong token", frameBytes(t, pasteCtrlV, "nope", "hello"), clipAuth},
		{"empty header", nil, clipMalformed},
		{"short header", good[:20], clipMalformed},
		{"truncated payload", good[:len(good)-1], clipMalformed},
		{"audio datagram", append([]byte("VPRT"), make([]byte, 60)...), clipMalformed},
		{"bad utf-8", bad(func(b []byte) []byte { b[len(b)-1] = 0xff; return b }), clipMalformed},
		{"NUL in text", bad(func(b []byte) []byte { b[len(b)-1] = 0; return b }), clipMalformed},
		{"oversize length", bad(func(b []byte) []byte { b[8], b[9], b[10], b[11] = 0xff, 0xff, 0xff, 0xff; return b[:44] }), clipTooLarge},
	}
	for _, c := range cases {
		if st, _ := s.process(bytes.NewReader(c.in)); st != c.want {
			t.Errorf("%s: status %d, want %d", c.name, st, c.want)
		}
	}
	if len(*calls) != 0 {
		t.Errorf("rejected requests ran commands: %+v", *calls)
	}

	// Disabled in config: authenticated peers get a distinct status and nothing runs.
	cfg.Clipboard = false
	if st, _ := s.process(bytes.NewReader(good)); st != clipDisabled || len(*calls) != 0 {
		t.Errorf("disabled: status %d, calls %+v", st, *calls)
	}
}

func TestServerDegradesWithMissingTools(t *testing.T) {
	cfg := defaultConfig()
	cfg.Token = "tok"
	frame := frameBytes(t, pasteCtrlV, "tok", "hello")

	// No clipboard tool: nothing pasted, status says so, log names the tools.
	d, calls, log := fakeDesktop(&cfg, "xdotool")
	s := serverFor(&cfg, d, "tok")
	if st, _ := s.process(bytes.NewReader(frame)); st != clipSetFailed || len(*calls) != 0 {
		t.Errorf("no clipboard tool: status %d calls %+v", st, *calls)
	}
	if !strings.Contains(log.String(), "xclip, xsel") {
		t.Errorf("log does not name the missing tools: %q", log.String())
	}

	// Clipboard tool but no key tool: clipboard is set, paste reported as failed.
	d, calls, log = fakeDesktop(&cfg, "xclip")
	s = serverFor(&cfg, d, "tok")
	if st, _ := s.process(bytes.NewReader(frame)); st != clipPasteFailed || len(*calls) != 1 {
		t.Errorf("no xdotool: status %d calls %+v", st, *calls)
	}
	if !strings.Contains(log.String(), "xdotool") {
		t.Errorf("log does not name xdotool: %q", log.String())
	}

	// A tool that fails at run time maps to the same statuses.
	d, _, _ = fakeDesktop(&cfg, "xclip", "xdotool")
	d.run = func(_ context.Context, c command, env map[string]string, text []byte) ([]byte, error) {
		if strings.HasSuffix(c.argv[0], "xdotool") {
			return nil, errors.New("boom")
		}
		return nil, nil
	}
	if st, _ := serverFor(&cfg, d, "tok").process(bytes.NewReader(frame)); st != clipPasteFailed {
		t.Errorf("xdotool failure: status %d", st)
	}

	// No graphical session at all.
	d, _, log = fakeDesktop(&cfg, "xclip", "xdotool")
	d.probe = func() probe { return fakeProbe(map[string]string{}, nil) }
	if st, _ := serverFor(&cfg, d, "tok").process(bytes.NewReader(frame)); st != clipSetFailed {
		t.Errorf("no session: status %d", st)
	}
	if !strings.Contains(log.String(), "no graphical session") {
		t.Errorf("log: %q", log.String())
	}
}

// A peer that connects and says nothing must not hold a slot forever.
func TestServerSlotLimit(t *testing.T) {
	cfg := defaultConfig()
	cfg.Token = "tok"
	d, _, _ := fakeDesktop(&cfg, "xclip", "xdotool")
	s := serverFor(&cfg, d, "tok")
	ln, err := testTLSListen(t)
	if err != nil {
		t.Fatal(err)
	}
	defer ln.Close()
	go s.serve(ln)

	var idle []net.Conn
	for i := 0; i < clipMaxConns; i++ {
		c, err := testTLSDial(t, ln.Addr().String())
		if err != nil {
			t.Fatal(err)
		}
		idle = append(idle, c)
	}
	defer func() {
		for _, c := range idle {
			c.Close()
		}
	}()
	time.Sleep(100 * time.Millisecond) // let the accept loop claim the slots
	c, err := net.Dial("tcp", ln.Addr().String())
	if err != nil {
		t.Fatal(err)
	}
	defer c.Close()
	c.SetDeadline(time.Now().Add(3 * time.Second))
	var r [1]byte
	if n, err := c.Read(r[:]); n != 0 || !errors.Is(err, io.EOF) {
		t.Errorf("unidentified over-limit connection got %v, %v; want EOF without protocol bytes", r, err)
	}
}

func TestClipboardConfig(t *testing.T) {
	c := defaultConfig()
	if !c.Clipboard || c.PasteMethod != pasteCtrlV {
		t.Fatalf("defaults: %+v", c)
	}
	dir := t.TempDir()
	path := filepath.Join(dir, "config")
	write := func(s string) { os.WriteFile(path, []byte(s), 0o600) }

	write("token=x\nclipboard=off\npaste_method=Ctrl+Shift+V\nsession_display=:3\nsession_wayland_display=wayland-2\nsession_xauthority=/a\n")
	c, err := loadConfig(path)
	if err != nil {
		t.Fatal(err)
	}
	if c.Clipboard || c.PasteMethod != pasteCtrlShiftV || c.SessionDisplay != ":3" || c.SessionWayland != "wayland-2" || c.SessionXauthority != "/a" {
		t.Errorf("parsed: %+v", c)
	}
	for _, bad := range []string{"clipboard=maybe\n", "paste_method=default\n", "paste_method=ctrl+c\n"} {
		write(bad)
		if _, err := loadConfig(path); err == nil {
			t.Errorf("%q accepted", bad)
		}
	}
	// A config written for the old daemon keeps working and gets the defaults.
	write("token=x\nlisten=:47226\n")
	if c, err := loadConfig(path); err != nil || !c.Clipboard || c.PasteMethod != pasteCtrlV {
		t.Errorf("old config: %+v, %v", c, err)
	}
}

func TestOverlayEnv(t *testing.T) {
	got := overlayEnv([]string{"A=1", "DISPLAY=:0", "B=2"}, map[string]string{"DISPLAY": ":9"})
	want := []string{"A=1", "B=2", "DISPLAY=:9"}
	if !reflect.DeepEqual(got, want) {
		t.Errorf("got %v", got)
	}
}
