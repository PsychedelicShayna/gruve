package main

import (
	"bytes"
	"context"
	"io"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"testing"
	"time"
)

func requirePhone(t *testing.T, r *phoneRegistry, token, legacy string, input bool) *phonePermit {
	t.Helper()
	p, ok := r.authorize(tok(token), tok(legacy), input)
	if !ok || p == nil || !p.valid() {
		t.Fatal("valid phone rejected")
	}
	return p
}

func waitRevoked(t *testing.T, p *phonePermit) {
	t.Helper()
	select {
	case <-p.ctx.Done():
	case <-time.After(time.Second):
		t.Fatal("access still active after registry change")
	}
}

func TestPhoneRevocationAcrossSources(t *testing.T) {
	cfg := testPhoneConfig(t)
	first, audio, keys, err := issuePhone(&cfg, "First", true)
	if err != nil {
		t.Fatal(err)
	}
	_, other, _, err := issuePhone(&cfg, "Second", false)
	if err != nil {
		t.Fatal(err)
	}
	var affected, remaining, shared []*phonePermit
	for range 5 {
		r, stop, err := watchPhones(cfg.PhonesFile, nil)
		if err != nil {
			t.Fatal(err)
		}
		defer stop()
		p := requirePhone(t, r, audio, cfg.Token, false)
		if requirePhone(t, r, keys, fixtureInputToken, true) != p {
			t.Fatal("different owners for the same phone")
		}
		if _, ok := r.authorize(tok(keys), tok(cfg.Token), false); ok {
			t.Fatal("input granted audio")
		}
		if _, ok := r.authorize(tok(audio), tok(fixtureInputToken), true); ok {
			t.Fatal("audio granted input")
		}
		affected = append(affected, p)
		remaining = append(remaining, requirePhone(t, r, other, cfg.Token, false))
		shared = append(shared, requirePhone(t, r, cfg.Token, cfg.Token, false))
	}
	if err := managePhones(cfg.PhonesFile, "remove-phone", first, "", io.Discard); err != nil {
		t.Fatal(err)
	}
	for i, p := range affected {
		waitRevoked(t, p)
		if !shared[i].valid() || !remaining[i].valid() {
			t.Fatal("unrelated credential revoked")
		}
	}
	if err := managePhones(cfg.PhonesFile, "retire-shared", "", "", io.Discard); err != nil {
		t.Fatal(err)
	}
	for i, p := range shared {
		waitRevoked(t, p)
		if !remaining[i].valid() {
			t.Fatal("retiring shared credentials dropped paired phone")
		}
	}
}

func TestPhoneAudioRotationBehindOneIP(t *testing.T) {
	cfg := testPhoneConfig(t)
	var sessions audioSessions
	r, stop, err := watchPhones(cfg.PhonesFile, sessions.purgeRevoked)
	if err != nil {
		t.Fatal(err)
	}
	defer stop()
	first, audio, _, err := issuePhone(&cfg, "First", false)
	if err != nil {
		t.Fatal(err)
	}
	_, other, _, err := issuePhone(&cfg, "Second", false)
	if err != nil {
		t.Fatal(err)
	}
	peer := &net.UDPAddr{IP: net.IPv4(127, 0, 0, 1), Port: 5000}
	a := requirePhone(t, r, audio, cfg.Token, false)
	b := requirePhone(t, r, other, cfg.Token, false)
	shared := requirePhone(t, r, cfg.Token, cfg.Token, false)
	when := time.Now()
	grant := func(p *phonePermit) audioGrant {
		g, err := sessions.grantFor(p, remoteIP(peer), &cfg, when)
		if err != nil {
			t.Fatal(err)
		}
		return g
	}
	check := func(g audioGrant, seq uint32, owner *phonePermit) {
		t.Helper()
		f, err := sessions.open(testSeal(t, g, seq, []byte{1, 2}), peer, cfg.Rate, cfg.Channels, when)
		if owner == nil && err == nil || owner != nil && (err != nil || f.owner != owner) {
			t.Fatal("wrong audio authorization")
		}
	}
	old, sibling, legacy := grant(a), grant(b), grant(shared)
	check(old, 0, a)
	check(sibling, 0, b)
	check(legacy, 0, shared)
	newer := grant(a)
	check(newer, 0, a)
	check(old, 1, nil)
	if err := managePhones(cfg.PhonesFile, "name-phone", first, "Renamed", io.Discard); err != nil {
		t.Fatal(err)
	}
	if requirePhone(t, r, audio, cfg.Token, false) != a {
		t.Fatal("rename disrupted live audio")
	}
	pending := grant(a)
	if err := managePhones(cfg.PhonesFile, "remove-phone", first, "", io.Discard); err != nil {
		t.Fatal(err)
	}
	waitRevoked(t, a)
	check(newer, 1, nil)
	check(pending, 1, nil)
	check(sibling, 1, b)
	check(legacy, 1, shared)
	if _, err := sessions.grantFor(a, remoteIP(peer), &cfg, when); err == nil {
		t.Fatal("grant issued with revoked authorization")
	}
}

func TestPhoneRegistryFailureDisablesSharedAndPaired(t *testing.T) {
	cfg := testPhoneConfig(t)
	_, audio, _, err := issuePhone(&cfg, "First", false)
	if err != nil {
		t.Fatal(err)
	}
	r, stop, err := watchPhones(cfg.PhonesFile, nil)
	if err != nil {
		t.Fatal(err)
	}
	defer stop()
	p := requirePhone(t, r, audio, cfg.Token, false)
	shared := requirePhone(t, r, cfg.Token, cfg.Token, false)
	if err := os.Remove(cfg.PhonesFile); err != nil {
		t.Fatal(err)
	}
	waitRevoked(t, p)
	waitRevoked(t, shared)
	for _, token := range []string{cfg.Token, audio} {
		if _, ok := r.authorize(tok(token), tok(cfg.Token), false); ok {
			t.Fatal("missing registry accepted credentials")
		}
	}
	if _, _, err := watchPhones(cfg.PhonesFile, nil); err == nil {
		t.Fatal("started with missing registry")
	}
}

func TestPhoneClipboardRevokedDuringBody(t *testing.T) {
	cfg := testPhoneConfig(t)
	id, audio, _, err := issuePhone(&cfg, "First", false)
	if err != nil {
		t.Fatal(err)
	}
	d, calls, _ := fakeDesktop(&cfg, "xclip", "xdotool")
	s := serverFor(&cfg, d, cfg.Token)
	r, stop, err := watchPhones(cfg.PhonesFile, nil)
	if err != nil {
		t.Fatal(err)
	}
	defer stop()
	s.phones = r
	p := requirePhone(t, r, audio, cfg.Token, false)
	request := frameBytes(t, pasteCtrlV, audio, "synthetic")
	reader, writer := io.Pipe()
	defer writer.Close()
	defer reader.Close()
	done := make(chan byte, 1)
	go func() { status, _ := s.process(reader); done <- status }()
	if _, err := writer.Write(request[:clipHeaderLen+1]); err != nil {
		t.Fatal(err)
	}
	if err := managePhones(cfg.PhonesFile, "remove-phone", id, "", io.Discard); err != nil {
		t.Fatal(err)
	}
	waitRevoked(t, p)
	if _, err := writer.Write(request[clipHeaderLen+1:]); err != nil {
		t.Fatal(err)
	}
	if <-done != clipAuth || len(*calls) != 0 {
		t.Fatal("revoked clipboard request had desktop effects")
	}
	input := bytes.NewReader(request)
	if status, _ := s.process(input); status != clipAuth || input.Len() != len(request)-clipHeaderLen {
		t.Fatal("revoked credential read the body")
	}
	if _, failed := s.health.errors["clipboard"]; failed {
		t.Fatal("intentional revocation reported as a clipboard fault")
	}
}

// Stall one real session at a known command boundary with injected tools.
// No desktop or display server is used.
func TestPhoneRevocationReleasesButton(t *testing.T) {
	for _, blocked := range []string{"typing", "pointer", "other phone copying"} {
		t.Run(blocked, func(t *testing.T) { testPhoneReleasesButton(t, blocked) })
	}
}

func testPhoneReleasesButton(t *testing.T, blocked string) {
	dir := t.TempDir()
	sleep, err := exec.LookPath("sleep")
	if err != nil {
		t.Fatal(err)
	}
	t.Setenv("PORTAL_SLEEP", sleep)
	t.Setenv("PATH", dir)
	t.Setenv("PORTAL_MARKER", filepath.Join(dir, "released"))
	for tool, script := range map[string]string{
		"xmodmap": `echo 'keycode 37 = Control_L
keycode 64 = Alt_L
keycode 50 = Shift_L
keycode 133 = Super_L'`,
		"xdotool": `if [ "$1" != "-" ]; then printf '%s' "$*" > "$PORTAL_MARKER"; exit; fi
while IFS= read -r action; do
  case "$action" in
    type*|click*)
       if [ -e "$PORTAL_MARKER.typing" ]; then : > "$PORTAL_MARKER.moved"; fi
       : > "$PORTAL_MARKER.typing"
       while [ ! -e "$PORTAL_MARKER.complete" ]; do "$PORTAL_SLEEP" 0.01; done
       printf 'X=0\nY=0\nSCREEN=0\nWINDOW=0\n' ;;
    mousedown*) printf 'X=0\nY=0\nSCREEN=0\nWINDOW=0\n' ;;
    mouseup*) printf '%s' "$action" > "$PORTAL_MARKER"
       printf 'X=0\nY=0\nSCREEN=0\nWINDOW=0\n' ;;
    mousemove*) : > "$PORTAL_MARKER.moved" ;;
  esac
done`,
	} {
		if err := os.WriteFile(filepath.Join(dir, tool), []byte("#!/bin/sh\n"+script+"\n"), 0700); err != nil {
			t.Fatal(err)
		}
	}
	cfg := testPhoneConfig(t)
	cfg.InputAllow = []string{"127.0.0.1"}
	cfg.InputToken = fixtureInputToken
	id, _, keys, err := issuePhone(&cfg, "", true)
	if err != nil {
		t.Fatal(err)
	}
	dt, _, _ := fakeDesktop(&cfg)
	dt.look = func(name string) (string, bool) { return filepath.Join(dir, name), name == "xdotool" }
	control := serverFor(&cfg, dt, cfg.Token)
	r, stop, err := watchPhones(cfg.PhonesFile, nil)
	if err != nil {
		t.Fatal(err)
	}
	defer stop()
	control.phones = r
	server := newInputServer(control)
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
	c.SetDeadline(time.Now().Add(3 * time.Second))
	send := func(op byte, data []byte) {
		if _, err := c.Write(portalFrame(op, keys, data)); err != nil {
			t.Fatal(err)
		}
	}
	send(portalOpen, nil)
	if status, _ := portalResponse(t, c, portalOpen); status != clipOK {
		t.Fatal("phone input denied")
	}
	send(portalButton, []byte{1, 1})
	if status, _ := portalResponse(t, c, portalButton); status != clipOK {
		t.Fatal("button not held")
	}
	marker := os.Getenv("PORTAL_MARKER")
	finishCopy := make(chan struct{}, 1)
	copied := make(chan byte, 1)
	if blocked == "other phone copying" {
		_, audio, _, err := issuePhone(&cfg, "Other", false)
		if err != nil {
			t.Fatal(err)
		}
		owner := requirePhone(t, r, audio, cfg.Token, false)
		started := make(chan struct{})
		dt.look = lookIn("xclip", "xdotool")
		dt.run = func(ctx context.Context, c command, env map[string]string, text []byte) ([]byte, error) {
			close(started)
			select {
			case <-finishCopy:
				return nil, nil
			case <-time.After(3 * time.Second):
				return nil, context.DeadlineExceeded
			}
		}
		go func() { status, _ := control.applyFor(owner, pasteNone, []byte("other")); copied <- status }()
		select {
		case <-started:
		case <-time.After(time.Second):
			t.Fatal("second phone did not start copying")
		}
	} else {
		if blocked == "typing" {
			send(portalText, bytes.Repeat([]byte("x"), 2048))
		} else {
			send(portalButton, []byte{4, 2})
		}
		send(portalMove, []byte{0, 1, 0, 1})
		waitInputFile(t, marker+".typing", nil)
	}
	if err := managePhones(cfg.PhonesFile, "remove-phone", id, "", io.Discard); err != nil {
		t.Fatal(err)
	}
	c.SetReadDeadline(time.Now().Add(time.Second))
	if _, err := c.Read(make([]byte, 1)); err == nil || os.IsTimeout(err) {
		t.Fatal("revoked input connection still active")
	}
	if err := os.WriteFile(marker+".complete", nil, 0600); err != nil {
		t.Fatal(err)
	}
	waitInputFile(t, marker, []byte("mouseup 1 getmouselocation --shell"))
	if blocked == "other phone copying" {
		finishCopy <- struct{}{}
		if <-copied != clipOK {
			t.Fatal("release waited behind unrelated clipboard operation")
		}
	}
	if _, err := os.Stat(marker + ".moved"); !os.IsNotExist(err) {
		t.Fatal("queued motion dispatched after revocation")
	}
}

func TestPhoneClipboardRevokedAfterCopy(t *testing.T) {
	cfg := testPhoneConfig(t)
	for _, tc := range []struct {
		method      pasteMethod
		duringPaste bool
		want        byte
	}{
		{pasteNone, false, clipOK},
		{pasteCtrlV, false, clipPasteFailed},
		{pasteType, true, clipPasteFailed},
	} {
		ctx, cancel := context.WithCancel(context.Background())
		p := &phonePermit{ctx: ctx, revoke: cancel}
		d, _, _ := fakeDesktop(&cfg, "xclip", "xdotool")
		calls := 0
		d.run = func(lifetime context.Context, c command, env map[string]string, text []byte) ([]byte, error) {
			calls++
			if !tc.duringPaste {
				cancel()
			}
			if calls == 1 {
				return nil, nil
			}
			if !tc.duringPaste || !c.slow {
				t.Fatal("unexpected command after copy")
			}
			cancel()
			if lifetime.Err() != nil {
				t.Fatal("interrupted key-up")
			}
			return nil, lifetime.Err()
		}
		status, _ := serverFor(&cfg, d, cfg.Token).applyFor(p, tc.method, bytes.Repeat([]byte("語"), 65))
		cancel()
		if status != tc.want || (calls == 2) != tc.duringPaste {
			t.Fatal("wrong clipboard state after cancellation")
		}
	}
}

func TestPhoneTextBoundaries(t *testing.T) {
	data := []byte("ab😀c語de⛄f")
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	var chunks []string
	if err := typeInChunks(ctx, data, 4, func(part []byte) error {
		chunks = append(chunks, string(part))
		return nil
	}); err != nil || len(chunks) != 3 || chunks[0] != "ab😀c" || chunks[1] != "語de⛄" || chunks[2] != "f" {
		t.Fatal("split UTF-8 text")
	}
}

func TestPhoneActionCompletesOnlyIfAlreadyStarted(t *testing.T) {
	dir := t.TempDir()
	start := filepath.Join(dir, "start")
	end := filepath.Join(dir, "end")
	argv := []string{"/bin/sh", "-c", `printf start > "$1"; sleep 0.2; printf end > "$2"`, "-", start, end}
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	done := make(chan error, 1)
	go func() { done <- runInputAction(ctx, session{}, argv) }()
	waitInputFile(t, start, []byte("start"))
	cancel()
	if err := <-done; err != nil {
		t.Fatal("interrupted action")
	}
	waitInputFile(t, end, []byte("end"))
	if err := runInputAction(ctx, session{}, argv); err != context.Canceled {
		t.Fatal("started action after revoke")
	}
}

// Delay the original completion beyond the deadline. The original child
// deliberately ignores any release sent over its now ambiguous pipe.
func TestPhoneLateBarrierCannotAcknowledgeRelease(t *testing.T) {
	dir := t.TempDir()
	sleep, err := exec.LookPath("sleep")
	if err != nil {
		t.Fatal(err)
	}
	t.Setenv("PATH", dir)
	marker := filepath.Join(dir, "release")
	t.Setenv("PORTAL_MARKER", marker)
	t.Setenv("PORTAL_SLEEP", sleep)
	const script = `#!/bin/sh
if [ "$1" != "-" ]; then
    [ -e "$PORTAL_MARKER.exited" ] || exit 1
    printf '%s' "$*" > "$PORTAL_MARKER"
    exit
fi
IFS= read -r first || exit 1
while [ ! -e "$PORTAL_MARKER.late" ]; do "$PORTAL_SLEEP" 0.01; done
printf 'X=0\nY=0\nSCREEN=0\nWINDOW=0\n'
if IFS= read -r ignored; then : > "$PORTAL_MARKER.queued"; fi
: > "$PORTAL_MARKER.exited"
`
	const mapping = "#!/bin/sh\necho 'keycode 37 = Control_L\nkeycode 64 = Alt_L\nkeycode 50 = Shift_L\nkeycode 133 = Super_L'\n"
	for name, body := range map[string]string{"xdotool": script, "xmodmap": mapping} {
		if err := os.WriteFile(filepath.Join(dir, name), []byte(body), 0700); err != nil {
			t.Fatal(err)
		}
	}
	i := &inputInjector{tool: filepath.Join(dir, "xdotool")}
	defer i.close()
	if err := i.run([]string{"mousedown", "1", "getmouselocation", "--shell"}); err != nil {
		t.Fatal(err)
	}
	if err := i.awaitBarrier(10 * time.Millisecond); err == nil {
		t.Fatal("expected missing barrier")
	}
	if err := os.WriteFile(marker+".late", nil, 0600); err != nil {
		t.Fatal(err)
	}
	if err := i.cleanup(&[4]bool{1: true}); err != nil {
		t.Fatal(err)
	}
	if data, err := os.ReadFile(marker); err != nil || string(data) != "mouseup 1" {
		t.Fatal("unconfirmed release after late completion")
	}
	if _, err := os.Stat(marker + ".queued"); !os.IsNotExist(err) {
		t.Fatal("used a desynchronized pipe for release")
	}
}
