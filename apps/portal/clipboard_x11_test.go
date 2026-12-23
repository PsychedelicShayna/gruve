package main

import (
	"bufio"
	"bytes"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"strings"
	"sync"
	"syscall"
	"testing"
	"time"
)

// Integration test against a private Xvfb with the real xclip and xdotool.
// It never touches the user's display: the X server is started with
// -displayfd on a free number, every tool gets DISPLAY from session_display,
// and DISPLAY/XAUTHORITY are removed from the test process environment. It is
// skipped when Xvfb, xclip, xdotool or xev is not installed.
type scratchX struct {
	display string
	xev     *exec.Cmd
	mu      sync.Mutex
	xevOut  bytes.Buffer
}

func startScratchX(t *testing.T) *scratchX {
	t.Helper()
	for _, tool := range []string{"Xvfb", "xclip", "xdotool", "xev"} {
		if _, ok := lookTool(tool); !ok {
			t.Skipf("%s not installed", tool)
		}
	}
	t.Setenv("DISPLAY", "")
	t.Setenv("XAUTHORITY", "")
	t.Setenv("WAYLAND_DISPLAY", "")

	pr, pw, err := os.Pipe()
	if err != nil {
		t.Fatal(err)
	}
	xvfb := exec.Command("Xvfb", "-displayfd", "3", "-screen", "0", "800x600x24", "-nolisten", "tcp")
	xvfb.ExtraFiles = []*os.File{pw}
	xvfb.Env = []string{"PATH=" + os.Getenv("PATH"), "HOME=" + t.TempDir()}
	if err := xvfb.Start(); err != nil {
		t.Fatal(err)
	}
	pw.Close()
	// SIGTERM, not Kill: Xvfb removes its /tmp/.X11-unix socket only on a clean exit.
	t.Cleanup(func() { xvfb.Process.Signal(syscall.SIGTERM); xvfb.Wait() })
	line, err := bufio.NewReader(pr).ReadString('\n')
	if err != nil {
		t.Fatalf("Xvfb gave no display number: %v", err)
	}
	s := &scratchX{display: ":" + strings.TrimSpace(line)}
	if s.display == ":0" {
		t.Fatal("refusing to use display :0")
	}

	s.xev = exec.Command("xev", "-display", s.display, "-geometry", "300x300+0+0", "-event", "keyboard")
	s.xev.Stdout = syncWriter{s}
	if err := s.xev.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { s.xev.Process.Kill(); s.xev.Wait() })
	s.focus(t, "Event Tester")
	return s
}

type syncWriter struct{ s *scratchX }

func (w syncWriter) Write(p []byte) (int, error) {
	w.s.mu.Lock()
	defer w.s.mu.Unlock()
	return w.s.xevOut.Write(p)
}

// tool runs a helper against the scratch display and returns its output. The
// output goes through a file, not a pipe: xclip -in forks into the background
// and would hold a pipe open, so reading it to EOF would never return.
func (s *scratchX) tool(t *testing.T, stdin string, name string, args ...string) string {
	t.Helper()
	f, err := os.CreateTemp(t.TempDir(), "out")
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	cmd := exec.Command(name, args...)
	cmd.Env = []string{"PATH=" + os.Getenv("PATH"), "DISPLAY=" + s.display}
	cmd.Stdin = strings.NewReader(stdin)
	cmd.Stdout, cmd.Stderr = f, f
	err = cmd.Run()
	out, _ := os.ReadFile(f.Name())
	if err != nil {
		t.Fatalf("%s %v: %v: %s", name, args, err, out)
	}
	return strings.TrimSpace(string(out))
}

func (s *scratchX) focus(t *testing.T, title string) {
	t.Helper()
	id := strings.Fields(s.tool(t, "", "xdotool", "search", "--sync", "--name", title))[0]
	s.tool(t, "", "xdotool", "windowfocus", "--sync", id)
}

var keysymRe = regexp.MustCompile(`keysym 0x[0-9a-f]+, (\w+)`)

// keys returns the keysym names xev saw as KeyPress, in order.
func (s *scratchX) keys() []string {
	s.mu.Lock()
	defer s.mu.Unlock()
	var out []string
	blocks := strings.Split(s.xevOut.String(), "KeyPress event")
	for _, b := range blocks[1:] {
		if m := keysymRe.FindStringSubmatch(b); m != nil {
			out = append(out, m[1])
		}
	}
	return out
}

func (s *scratchX) waitKeys(t *testing.T, n int) []string {
	t.Helper()
	deadline := time.Now().Add(5 * time.Second)
	for time.Now().Before(deadline) {
		if k := s.keys(); len(k) >= n {
			return k
		}
		time.Sleep(50 * time.Millisecond)
	}
	t.Fatalf("timed out waiting for %d key presses, saw %v", n, s.keys())
	return nil
}

func (s *scratchX) clear() {
	s.mu.Lock()
	s.xevOut.Reset()
	s.mu.Unlock()
}

// clipClient is a stand-in phone: it sends one frame and returns the status.
func clipClient(t *testing.T, addr string, frame []byte) byte {
	t.Helper()
	c, err := testTLSDial(t, addr)
	if err != nil {
		t.Fatal(err)
	}
	defer c.Close()
	c.SetDeadline(time.Now().Add(15 * time.Second))
	c.Write(frame)
	var r [1]byte
	if _, err := c.Read(r[:]); err != nil {
		t.Fatal(err)
	}
	return r[0]
}

func startClipServerOn(t *testing.T, cfg *config) string {
	t.Helper()
	cfg.Token = "scratch-token"
	d := newDesktop(cfg)
	s := newClipServer(cfg, tok(cfg.Token), d)
	ln, err := testTLSListen(t)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { ln.Close() })
	go s.serve(ln)
	return ln.Addr().String()
}

func TestX11ClipboardAndKeyMethods(t *testing.T) {
	x := startScratchX(t)
	cfg := defaultConfig()
	cfg.SessionDisplay = x.display
	addr := startClipServerOn(t, &cfg)

	text := "phone → PC: héllo $(x) \"q\" 'q'"
	cases := []struct {
		method pasteMethod
		keys   []string // the tail xev must see
	}{
		{pasteCtrlV, []string{"Control_L", "v"}},
		{pasteCtrlShiftV, []string{"Control_L", "Shift_L", "V"}},
		{pasteCtrlInsert, []string{"Control_L", "Insert"}},
		{pastePlainP, []string{"p"}},
	}
	for _, c := range cases {
		x.clear()
		if st := clipClient(t, addr, frameBytes(t, c.method, cfg.Token, text)); st != clipOK {
			t.Fatalf("%s: status %d (%s)", c.method, st, clipStatusText(byte(st)))
		}
		got := x.waitKeys(t, len(c.keys))
		if fmt.Sprint(got) != fmt.Sprint(c.keys) {
			t.Errorf("%s: xev saw %v, want %v", c.method, got, c.keys)
		}
		if clip := x.tool(t, "", "xclip", "-selection", "clipboard", "-out"); clip != text {
			t.Errorf("%s: clipboard = %q, want %q", c.method, clip, text)
		}
	}

	// none: clipboard set, no key events.
	x.clear()
	if st := clipClient(t, addr, frameBytes(t, pasteNone, cfg.Token, "only the clipboard")); st != clipOK {
		t.Fatalf("none: status %d", st)
	}
	time.Sleep(300 * time.Millisecond)
	if k := x.keys(); len(k) != 0 {
		t.Errorf("none pressed keys: %v", k)
	}
	if clip := x.tool(t, "", "xclip", "-selection", "clipboard", "-out"); clip != "only the clipboard" {
		t.Errorf("none: clipboard = %q", clip)
	}

}

// Real paste into a real terminal: Ctrl+Shift+V and typing both deliver the
// text to a program reading the tty.
func TestX11PasteIntoTerminal(t *testing.T) {
	x := startScratchX(t)
	if _, ok := lookTool("xterm"); !ok {
		t.Skip("xterm not installed")
	}
	out := filepath.Join(t.TempDir(), "received")
	// xterm only pastes CLIPBOARD on Ctrl+Shift+V when its translations say so; they do not by default everywhere.
	term := exec.Command("xterm", "-display", x.display, "-u8", "-geometry", "40x10+300+0", "-T", "vp-scratch-term",
		"-xrm", "XTerm*VT100.translations: #override Ctrl Shift <Key>V: insert-selection(CLIPBOARD)",
		"-e", "sh", "-c", "cat > "+out)
	term.Env = []string{"PATH=" + os.Getenv("PATH"), "HOME=" + t.TempDir(), "DISPLAY=" + x.display, "LC_ALL=C.UTF-8"}
	if err := term.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { term.Process.Kill(); term.Wait() })
	x.focus(t, "vp-scratch-term")

	cfg := defaultConfig()
	cfg.SessionDisplay = x.display
	addr := startClipServerOn(t, &cfg)

	read := func() string { b, _ := os.ReadFile(out); return string(b) }
	waitFor := func(want string) {
		t.Helper()
		deadline := time.Now().Add(5 * time.Second)
		for time.Now().Before(deadline) {
			if strings.Contains(read(), want) {
				return
			}
			time.Sleep(50 * time.Millisecond)
		}
		t.Fatalf("terminal received %q, want it to contain %q", read(), want)
	}

	if st := clipClient(t, addr, frameBytes(t, pasteCtrlShiftV, cfg.Token, "pasted via ctrl+shift+v\n")); st != clipOK {
		t.Fatalf("status %d", st)
	}
	waitFor("pasted via ctrl+shift+v")

	// Assert the text a consumer receives, not xev's transient keysym name:
	// xdotool restores temporary Unicode mappings before xev may inspect them.
	cfg.PasteMethod = pasteType
	const typed = "typed by xdotool café $HOME `id`"
	if st := clipClient(t, addr, frameBytes(t, pasteDefault, cfg.Token, typed+"\n")); st != clipOK {
		t.Fatalf("status %d", st)
	}
	waitFor(typed)
}

// The paste subcommand path: re-paste whatever is on the clipboard already.
func TestX11PasteNow(t *testing.T) {
	x := startScratchX(t)
	cfg := defaultConfig()
	cfg.SessionDisplay = x.display
	cfg.Token = "t"
	srv := newClipServer(&cfg, tok("t"), newDesktop(&cfg))

	x.tool(t, "from the clipboard", "xclip", "-selection", "clipboard", "-in")
	x.clear()
	if err := srv.pasteNow(pasteCtrlV); err != nil {
		t.Fatal(err)
	}
	if got := x.waitKeys(t, 2); fmt.Sprint(got) != "[Control_L v]" {
		t.Errorf("saw %v", got)
	}
	x.clear()
	if err := srv.pasteNow(pasteType); err != nil {
		t.Fatal(err)
	}
	want := "f r o m space t h e space c l i p b o a r d"
	if got := x.waitKeys(t, 18); strings.Join(got[:18], " ") != want {
		t.Errorf("saw %v", got)
	}
}
