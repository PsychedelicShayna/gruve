package main

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"sort"
	"strings"
	"sync"
	"time"
	"unicode/utf8"
)

type sessionKind int

const (
	sessX11 sessionKind = iota + 1
	sessWayland
)

func (k sessionKind) String() string {
	switch k {
	case sessX11:
		return "x11"
	case sessWayland:
		return "wayland"
	}
	return "none"
}

// probe is everything session detection reads from the machine, so tests can
// feed it a fake one.
type probe struct {
	env      map[string]string // process environment, topped up from the systemd user manager
	home     string
	glob     func(pattern string) []string
	isSocket func(path string) bool
	exists   func(path string) bool
}

// session is a resolved graphical session: which family of tools to use and
// the environment those tools need to reach it.
type session struct {
	kind sessionKind
	env  map[string]string // DISPLAY/XAUTHORITY or WAYLAND_DISPLAY/XDG_RUNTIME_DIR to set for the tools
	why  string            // how it was chosen, for the log
}

// A daemon started by systemd --user gets the manager's environment as of its
// start. If that was before the desktop imported DISPLAY (or the user logged in
// later), the variables are absent, so detection also looks at the manager's
// current environment and finally at the sockets on disk.
const x11SocketDir = "/tmp/.X11-unix"

func detectSession(p probe, cfg *config) (session, error) {
	runtime := p.env["XDG_RUNTIME_DIR"]
	hint := strings.ToLower(p.env["XDG_SESSION_TYPE"])
	switch {
	case cfg.SessionDisplay != "" && cfg.SessionWayland == "":
		hint = "x11"
	case cfg.SessionWayland != "" && cfg.SessionDisplay == "":
		hint = "wayland"
	}

	x11Display := firstNonEmpty(cfg.SessionDisplay, p.env["DISPLAY"])
	x11Why := "DISPLAY"
	if cfg.SessionDisplay != "" {
		x11Why = "session_display"
	}
	if x11Display != "" && strings.HasPrefix(x11Display, ":") {
		num := strings.SplitN(strings.TrimPrefix(x11Display, ":"), ".", 2)[0]
		if !p.isSocket(filepath.Join(x11SocketDir, "X"+num)) {
			x11Display = "" // stale value; fall through to the scan
		}
	}
	if x11Display == "" {
		var socks []string
		for _, s := range p.glob(filepath.Join(x11SocketDir, "X*")) {
			if p.isSocket(s) {
				socks = append(socks, s)
			}
		}
		sort.Strings(socks)
		if len(socks) > 0 {
			x11Display = ":" + strings.TrimPrefix(filepath.Base(socks[0]), "X")
			x11Why = "socket " + socks[0]
		}
	}

	wlDisplay := firstNonEmpty(cfg.SessionWayland, p.env["WAYLAND_DISPLAY"])
	wlWhy := "WAYLAND_DISPLAY"
	if cfg.SessionWayland != "" {
		wlWhy = "session_wayland_display"
	}
	wlPath := func(name string) string {
		if filepath.IsAbs(name) {
			return name
		}
		return filepath.Join(runtime, name)
	}
	if wlDisplay != "" && (runtime == "" && !filepath.IsAbs(wlDisplay) || !p.isSocket(wlPath(wlDisplay))) {
		wlDisplay = "" // not reachable from here; fall through to the scan
	}
	if wlDisplay == "" && runtime != "" {
		var socks []string
		for _, s := range p.glob(filepath.Join(runtime, "wayland-*")) {
			if !strings.HasSuffix(s, ".lock") && p.isSocket(s) {
				socks = append(socks, s)
			}
		}
		sort.Strings(socks)
		if len(socks) > 0 {
			wlDisplay = filepath.Base(socks[0])
			wlWhy = "socket " + socks[0]
		}
	}

	useWayland := false
	switch {
	case x11Display == "" && wlDisplay == "":
		return session{}, fmt.Errorf("no graphical session found (XDG_SESSION_TYPE=%q DISPLAY=%q WAYLAND_DISPLAY=%q, no X11 or Wayland socket); set session_display= or session_wayland_display= in the config",
			p.env["XDG_SESSION_TYPE"], p.env["DISPLAY"], p.env["WAYLAND_DISPLAY"])
	case x11Display == "":
		useWayland = true
	case wlDisplay == "":
		useWayland = false
	default:
		useWayland = hint != "x11"
	}

	if useWayland {
		return session{
			kind: sessWayland,
			env:  map[string]string{"WAYLAND_DISPLAY": wlDisplay, "XDG_RUNTIME_DIR": runtime},
			why:  fmt.Sprintf("wayland via %s (XDG_SESSION_TYPE=%q)", wlWhy, hint),
		}, nil
	}
	env := map[string]string{"DISPLAY": x11Display}
	xauth := firstNonEmpty(cfg.SessionXauthority, p.env["XAUTHORITY"])
	if xauth == "" && p.home != "" && p.exists(filepath.Join(p.home, ".Xauthority")) {
		xauth = filepath.Join(p.home, ".Xauthority")
	}
	if xauth == "" && runtime != "" {
		for _, pat := range []string{".mutter-Xwaylandauth.*", "xauth_*"} {
			if m := p.glob(filepath.Join(runtime, pat)); len(m) > 0 {
				sort.Strings(m)
				xauth = m[0]
				break
			}
		}
	}
	if xauth != "" {
		env["XAUTHORITY"] = xauth
	}
	return session{
		kind: sessX11,
		env:  env,
		why:  fmt.Sprintf("x11 via %s (XDG_SESSION_TYPE=%q)", x11Why, hint),
	}, nil
}

func firstNonEmpty(ss ...string) string {
	for _, s := range ss {
		if s != "" {
			return s
		}
	}
	return ""
}

// liveProbe reads the real machine. Variables missing from the daemon's own
// environment are taken from `systemctl --user show-environment`.
func liveProbe() probe {
	env := map[string]string{}
	for _, kv := range os.Environ() {
		if k, v, ok := strings.Cut(kv, "="); ok {
			env[k] = v
		}
	}
	want := []string{"DISPLAY", "WAYLAND_DISPLAY", "XAUTHORITY", "XDG_SESSION_TYPE", "XDG_RUNTIME_DIR"}
	missing := false
	for _, k := range want {
		if env[k] == "" {
			missing = true
		}
	}
	if missing {
		ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
		defer cancel()
		if out, err := exec.CommandContext(ctx, "systemctl", "--user", "show-environment").Output(); err == nil {
			for _, line := range strings.Split(string(out), "\n") {
				k, v, ok := strings.Cut(line, "=")
				if !ok || env[k] != "" {
					continue
				}
				for _, w := range want {
					if k == w {
						env[k] = v
					}
				}
			}
		}
	}
	home, _ := os.UserHomeDir()
	return probe{
		env:  env,
		home: home,
		glob: func(pat string) []string { m, _ := filepath.Glob(pat); return m },
		isSocket: func(path string) bool {
			fi, err := os.Stat(path)
			return err == nil && fi.Mode()&os.ModeSocket != 0
		},
		exists: func(path string) bool { _, err := os.Stat(path); return err == nil },
	}
}

// lookTool finds a binary on PATH, then in the usual system directories,
// because a systemd user unit's PATH can be shorter than a login shell's.
func lookTool(name string) (string, bool) {
	if p, err := exec.LookPath(name); err == nil {
		return p, true
	}
	for _, d := range []string{"/usr/bin", "/usr/local/bin", "/bin"} {
		p := filepath.Join(d, name)
		if fi, err := os.Stat(p); err == nil && fi.Mode().IsRegular() && fi.Mode()&0o111 != 0 {
			return p, true
		}
	}
	return "", false
}

// Typing is slow by design (a delay per key), so it gets a longer deadline and
// a length cap that keeps the worst case inside that deadline.
const (
	maxTypeLen  = 4096
	typeTimeout = 30 * time.Second
)

// command is one external invocation. stdin feeds it the text; out captures
// its stdout as the result; slow selects the longer typing deadline.
type command struct {
	argv  []string
	stdin bool
	out   bool
	slow  bool
}

type missingToolError struct{ tools []string }

func (e missingToolError) Error() string {
	return "none of " + strings.Join(e.tools, ", ") + " found in PATH, /usr/bin or /usr/local/bin"
}

// copyCommand picks the clipboard setter for the session. The text goes in on
// stdin, never argv, so it cannot be mistaken for a flag and has no size limit.
func copyCommand(kind sessionKind, look func(string) (string, bool)) (command, error) {
	switch kind {
	case sessX11:
		if p, ok := look("xclip"); ok {
			return command{argv: []string{p, "-selection", "clipboard", "-in"}, stdin: true}, nil
		}
		if p, ok := look("xsel"); ok {
			return command{argv: []string{p, "--clipboard", "--input"}, stdin: true}, nil
		}
		return command{}, missingToolError{[]string{"xclip", "xsel"}}
	case sessWayland:
		if p, ok := look("wl-copy"); ok {
			return command{argv: []string{p}, stdin: true}, nil
		}
		return command{}, missingToolError{[]string{"wl-copy"}}
	}
	return command{}, errors.New("no session")
}

// readCommand picks the clipboard reader for the session.
func readCommand(kind sessionKind, look func(string) (string, bool)) (command, error) {
	switch kind {
	case sessX11:
		if p, ok := look("xclip"); ok {
			return command{argv: []string{p, "-selection", "clipboard", "-out"}, out: true}, nil
		}
		if p, ok := look("xsel"); ok {
			return command{argv: []string{p, "--clipboard", "--output"}, out: true}, nil
		}
		return command{}, missingToolError{[]string{"xclip", "xsel"}}
	case sessWayland:
		if p, ok := look("wl-paste"); ok {
			return command{argv: []string{p, "--no-newline"}, out: true}, nil
		}
		return command{}, missingToolError{[]string{"wl-paste"}}
	}
	return command{}, errors.New("no session")
}

// pasteCommand builds the key injection for a concrete method. Methods:
//   - ctrl+v, ctrl+shift+v, ctrl+insert, p: the key chord only; the focused
//     application decides what it means (p only pastes in vim-like normal mode;
//     ctrl+insert is "copy" in CUA-style editors).
//   - type: the text itself, typed key by key from stdin.
func pasteCommand(kind sessionKind, m pasteMethod, look func(string) (string, bool)) (command, error) {
	switch kind {
	case sessX11:
		p, ok := look("xdotool")
		if !ok {
			return command{}, missingToolError{[]string{"xdotool"}}
		}
		switch m {
		case pasteCtrlV:
			return command{argv: []string{p, "key", "--clearmodifiers", "ctrl+v"}}, nil
		case pasteCtrlShiftV:
			return command{argv: []string{p, "key", "--clearmodifiers", "ctrl+shift+v"}}, nil
		case pasteCtrlInsert:
			return command{argv: []string{p, "key", "--clearmodifiers", "ctrl+Insert"}}, nil
		case pastePlainP:
			return command{argv: []string{p, "key", "--clearmodifiers", "p"}}, nil
		case pasteType:
			return command{argv: []string{p, "type", "--clearmodifiers", "--delay", "2", "--file", "-"}, stdin: true, slow: true}, nil
		}
	case sessWayland:
		p, ok := look("wtype")
		if !ok {
			return command{}, missingToolError{[]string{"wtype"}}
		}
		switch m {
		case pasteCtrlV:
			return command{argv: []string{p, "-M", "ctrl", "-k", "v", "-m", "ctrl"}}, nil
		case pasteCtrlShiftV:
			return command{argv: []string{p, "-M", "ctrl", "-M", "shift", "-k", "v", "-m", "shift", "-m", "ctrl"}}, nil
		case pasteCtrlInsert:
			return command{argv: []string{p, "-M", "ctrl", "-k", "Insert", "-m", "ctrl"}}, nil
		case pastePlainP:
			return command{argv: []string{p, "-k", "p"}}, nil
		case pasteType:
			return command{argv: []string{p, "-"}, stdin: true, slow: true}, nil
		}
	default:
		return command{}, errors.New("no session")
	}
	return command{}, fmt.Errorf("paste method %s has no key action", m)
}

// runCommand runs c with the session's variables overlaid on the daemon's own
// environment. Unless c.out is set, stdout and stderr go to one temp file, not
// a pipe: xclip and wl-copy fork into the background to own the selection, and
// a forked child holding a pipe open would block Wait forever, while a file
// cannot. The file content is only used to explain a failure. With c.out the
// command is a reader (xclip -o) that does not fork, and stdout is returned.
func runCommand(parent context.Context, c command, env map[string]string, text []byte, timeout time.Duration) ([]byte, error) {
	ctx, cancel := context.WithTimeout(parent, timeout)
	defer cancel()
	cmd := exec.CommandContext(ctx, c.argv[0], c.argv[1:]...)
	cmd.Env = overlayEnv(os.Environ(), env)
	if c.stdin {
		cmd.Stdin = bytes.NewReader(text)
	}
	errFile, err := os.CreateTemp("", "voiceportald-cmd-*")
	if err != nil {
		return nil, err
	}
	defer os.Remove(errFile.Name())
	defer errFile.Close()
	var out bytes.Buffer
	cmd.Stderr = errFile
	if c.out {
		cmd.Stdout = &out
	} else {
		cmd.Stdout = errFile
	}
	if err := cmd.Run(); err != nil {
		msg, _ := os.ReadFile(errFile.Name())
		return nil, fmt.Errorf("%s: %w: %s", filepath.Base(c.argv[0]), err, strings.TrimSpace(string(msg)))
	}
	return out.Bytes(), nil
}

func overlayEnv(base []string, set map[string]string) []string {
	out := make([]string, 0, len(base)+len(set))
	for _, kv := range base {
		k, _, _ := strings.Cut(kv, "=")
		if _, over := set[k]; !over {
			out = append(out, kv)
		}
	}
	for k, v := range set {
		out = append(out, k+"="+v)
	}
	sort.Strings(out)
	return out
}

// desktop does the clipboard set and the paste on the user's session. Fields
// are hooks so tests can replace the machine.
type desktop struct {
	// A waiting input cleanup (writer) runs before the next paste group
	// (reader), even while another phone owns clipboard transaction order.
	releases sync.RWMutex
	cfg      *config
	probe    func() probe
	look     func(string) (string, bool)
	run      func(ctx context.Context, c command, env map[string]string, text []byte) ([]byte, error)
	logf     func(format string, args ...any)
	timeout  time.Duration
}

func newDesktop(cfg *config) *desktop {
	d := &desktop{cfg: cfg, probe: liveProbe, look: lookTool, logf: logf, timeout: 10 * time.Second}
	d.run = func(ctx context.Context, c command, env map[string]string, text []byte) ([]byte, error) {
		if c.slow {
			return runCommand(ctx, c, env, text, typeTimeout)
		}
		return runCommand(ctx, c, env, text, d.timeout)
	}
	return d
}

// resolve re-detects the session on every request: the user may have logged
// in, out or switched between X11 and Wayland since the daemon started.
func (d *desktop) resolve() (session, error) {
	return detectSession(d.probe(), d.cfg)
}

// report logs which tools exist for the detected session, once at startup.
func (d *desktop) report() {
	s, err := d.resolve()
	if err != nil {
		d.logf("clipboard: enabled, but %v (will retry on each request)", err)
		return
	}
	d.logf("clipboard: session %s", s.why)
	if _, err := copyCommand(s.kind, d.look); err != nil {
		d.logf("clipboard: cannot set clipboard: %v", err)
	}
	if _, err := pasteCommand(s.kind, pasteCtrlV, d.look); err != nil {
		d.logf("clipboard: cannot paste: %v", err)
	}
}

// setClipboard puts text on the system clipboard of the user's session.
func (d *desktop) setClipboard(s session, text []byte) error {
	c, err := copyCommand(s.kind, d.look)
	if err != nil {
		return err
	}
	// A selection owner may outlive the tool. Finish the copy under the
	// original timeout so revocation cannot turn success into a false failure.
	_, err = d.run(context.Background(), c, s.env, text)
	return err
}

// getClipboard reads the current clipboard text of the user's session.
func (d *desktop) getClipboard(s session) ([]byte, error) {
	c, err := readCommand(s.kind, d.look)
	if err != nil {
		return nil, err
	}
	return d.run(context.Background(), c, s.env, nil)
}

// paste performs one paste method; text is only used by pasteType.
func (d *desktop) paste(ctx context.Context, s session, m pasteMethod, text []byte) error {
	if m == pasteNone {
		return nil
	}
	if m == pasteType && len(text) > maxTypeLen {
		return fmt.Errorf("text is %d bytes, too long to type (limit %d); use a paste key method", len(text), maxTypeLen)
	}
	c, err := pasteCommand(s.kind, m, d.look)
	if err != nil {
		return err
	}
	bounded, cancel := context.WithTimeout(context.WithoutCancel(ctx), typeTimeout)
	defer cancel()
	emit := func(part []byte) error {
		d.releases.RLock()
		defer d.releases.RUnlock()
		if err := ctx.Err(); err != nil {
			return err
		}
		// Let key-up and modifier restoration finish on revocation. A
		// stalled managed command has its own shorter teardown bound.
		commandCtx := bounded
		if ctx.Done() != nil {
			var stop context.CancelFunc
			commandCtx, stop = context.WithTimeout(bounded, 2*time.Second)
			defer stop()
		}
		_, err := d.run(commandCtx, c, s.env, part)
		return err
	}
	if m != pasteType {
		return emit(nil)
	}
	return typeInChunks(ctx, text, 32, emit)
}

// Managed sessions stop between short complete commands. Both protocols
// validate UTF-8 before dispatch. Keep one command for local and legacy use.
func typeInChunks(ctx context.Context, text []byte, runes int, emit func([]byte) error) error {
	if ctx.Done() == nil {
		return emit(text)
	}
	for len(text) > 0 {
		if err := ctx.Err(); err != nil {
			return err
		}
		n := 0
		for range runes {
			if n == len(text) {
				break
			}
			_, size := utf8.DecodeRune(text[n:])
			n += size
		}
		if err := emit(text[:n]); err != nil {
			return err
		}
		text = text[n:]
	}
	return nil
}
