//go:build linux

package main

import (
	"bufio"
	"context"
	"crypto/sha256"
	"crypto/tls"
	"errors"
	"fmt"
	"io"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"testing"
	"time"
)

// Exercise the actual TLS handlers with the same wire frames. The Go side
// has a closed PATH containing only test scripts. The Rust side has no
// desktop implementation. Neither fixture receives production secrets.
func TestReceiverInputParity(t *testing.T) {
	bin := os.Getenv("VOICEPORTAL_RUST_INPUT_PROBE")
	if bin == "" {
		t.Skip("set VOICEPORTAL_RUST_INPUT_PROBE to the absolute input_probe path")
	}
	if !filepath.IsAbs(bin) {
		t.Fatal("expected absolute input_probe path")
	}
	for _, target := range []string{"go", "rust"} {
		t.Run(target, func(t *testing.T) {
			cfg := testPhoneConfig(t)
			cfg.InputToken = fixtureInputToken
			cfg.InputAllow = []string{"127.0.0.1"}
			id, audio, input, err := issuePhone(&cfg, "Test", true)
			parityOK(t, err)
			dir := t.TempDir()
			pin, err := provisionIdentity(dir)
			parityOK(t, err)
			cfg.TLSCert = filepath.Join(dir, "server-cert.pem")
			cfg.TLSKey = filepath.Join(dir, "server-key.pem")
			peer := tlsPeer{T: t, client: &tls.Config{InsecureSkipVerify: true, VerifyConnection: func(state tls.ConnectionState) error {
				if len(state.PeerCertificates) > 0 && fmt.Sprintf("%x", sha256.Sum256(state.PeerCertificates[0].RawSubjectPublicKeyInfo)) == pin {
					return nil
				}
				return errors.New("unexpected input fixture identity")
			}}}
			var released func()
			if target == "go" {
				released = goInputPeer(t, &cfg, &peer, dir)
			} else {
				released = rustInputPeer(t, &cfg, &peer, dir, bin)
			}
			dial := func() *tls.Conn {
				c := peer.connect(peer.control, tls.VersionTLS13)
				t.Cleanup(func() { c.Close() })
				return c
			}
			send := func(c *tls.Conn, op byte, token string, body []byte, want byte) {
				t.Helper()
				parityOK(t, c.SetDeadline(time.Now().Add(3*time.Second)))
				_, err := c.Write(portalFrame(op, token, body))
				parityOK(t, err)
				status, reply := portalResponse(t, c, op)
				if status != want {
					t.Fatalf("op %d returned %d, want %d", op, status, want)
				}
				if status != 0 && reply["message"] == nil {
					t.Fatal("missing input diagnostics")
				}
			}
			open := func(token string) *tls.Conn {
				t.Helper()
				until := time.Now().Add(2 * time.Second)
				for {
					c := dial()
					_, err := c.Write(portalFrame(portalOpen, token, nil))
					parityOK(t, err)
					status, reply := portalResponse(t, c, portalOpen)
					if status == clipOK {
						if reply["backend"] != "x11" || reply["idle_timeout_ms"] != float64(3000) {
							t.Fatal("unexpected OPEN reply")
						}
						return c
					}
					c.Close()
					if status != clipBusy || time.Now().After(until) {
						t.Fatalf("OPEN failed with status %d", status)
					}
					time.Sleep(5 * time.Millisecond)
				}
			}
			ended := func(c *tls.Conn) {
				t.Helper()
				parityOK(t, c.SetReadDeadline(time.Now().Add(time.Second)))
				if _, err := c.Read(make([]byte, 1)); err == nil || os.IsTimeout(err) {
					t.Fatal("input session remained open")
				}
				c.Close()
			}
			send(dial(), portalOpen, audio, nil, clipAuth)
			send(dial(), portalHeartbeat, input, nil, portalNotOpen)
			c := open(input)
			send(dial(), portalOpen, cfg.InputToken, nil, clipBusy)
			send(dial(), portalOpen, audio, nil, clipAuth)
			send(c, portalMove, input, []byte{0x08, 0, 0xf8, 0}, clipOK)
			send(c, portalButton, input, []byte{7, 2}, clipOK)
			send(c, portalAction, input, []byte("unknown"), clipMalformed)
			send(c, portalAction, input, []byte("fixture"), clipOK)
			send(c, portalText, input, []byte("1é🌊2世界"), clipOK)
			send(c, portalHeartbeat, input, nil, clipOK)
			send(c, portalClose, input, nil, clipOK)
			ended(c)
			for _, bad := range []struct {
				op   byte
				data []byte
			}{
				{portalKey, []byte{0, 185, 0, 0}}, {portalKey, []byte{0, 1, 16, 0}},
				{portalMove, []byte{0x08, 1, 0, 0}}, {portalButton, []byte{4, 1}},
			} {
				c = open(input)
				send(c, bad.op, input, bad.data, clipMalformed)
				ended(c)
			}
			c = open(input)
			// Both tokens are independently valid. They may never switch mid-session.
			send(c, portalHeartbeat, cfg.InputToken, nil, clipAuth)
			ended(c)
			c = open(input)
			send(c, portalKey, input, []byte{0, 1, 1, 1}, clipOK)
			send(c, portalKey, input, []byte{0, 1, 1, 1}, clipOK)
			send(c, portalButton, input, []byte{1, 1}, clipOK)
			send(c, portalButton, input, []byte{1, 1}, clipOK)
			parityOK(t, managePhones(cfg.PhonesFile, "remove-phone", id, "", io.Discard))
			ended(c)
			released()
			send(dial(), portalOpen, input, nil, clipAuth)
			c = open(cfg.InputToken)
			send(c, portalClose, cfg.InputToken, nil, clipOK)
			ended(c)
		})
	}
}

func goInputPeer(t *testing.T, cfg *config, peer *tlsPeer, dir string) func() {
	t.Helper()
	if !filepath.IsAbs(dir) || len(filepath.SplitList(dir)) != 1 {
		t.Fatal("fixture requires one absolute PATH entry")
	}
	t.Setenv("PATH", dir)
	t.Setenv("HOME", dir)
	t.Setenv("XDG_RUNTIME_DIR", dir)
	for _, key := range []string{"DISPLAY", "WAYLAND_DISPLAY", "XAUTHORITY", "BASH_ENV", "ENV", "LD_PRELOAD", "LD_LIBRARY_PATH"} {
		t.Setenv(key, "")
	}
	cfg.SessionDisplay = "invalid-fixture-display"
	cfg.SessionXauthority = filepath.Join(dir, "no-xauthority")
	marker := filepath.Join(dir, "released")
	t.Setenv("VP_INPUT_MARKER", marker)
	for name, script := range map[string]string{
		"xmodmap": `echo 'keycode 37 = Control_L
keycode 64 = Alt_L
keycode 50 = Shift_L
keycode 133 = Super_L
keycode 38 = a A'`,
		"xdotool": `while IFS= read -r cmd; do
 case "$cmd" in
  'mouseup 1 keyup --delay 0 38 keyup --delay 0 37 getmouselocation --shell') : > "$VP_INPUT_MARKER" ;;
 esac
 printf 'X=0\nY=0\nSCREEN=0\nWINDOW=0\n'
done`,
		"fixture": "exit 0",
	} {
		parityOK(t, os.WriteFile(filepath.Join(dir, name), []byte("#!/bin/sh\n"+script+"\n"), 0700))
	}
	// loadInputKeyboard performs a separate lookup with a system fallback.
	// Check its actual lookup before starting the listener and on every OPEN.
	stub := func(name string) bool {
		path := filepath.Join(dir, name)
		fi, err := os.Lstat(path)
		got, ok := lookTool(name)
		return err == nil && fi.Mode().IsRegular() && fi.Mode().Perm() == 0700 && ok && got == path
	}
	if !stub("xmodmap") || !stub("xdotool") || !stub("fixture") {
		t.Fatal("private input stubs unavailable")
	}
	cfg.InputActions = map[string][]string{"fixture": {filepath.Join(dir, "fixture")}}
	dt, _, _ := fakeDesktop(cfg)
	dt.look = func(name string) (string, bool) {
		return filepath.Join(dir, "xdotool"), name == "xdotool" && stub("xdotool") && stub("xmodmap")
	}
	control := serverFor(cfg, dt, cfg.Token)
	reg, stop, err := watchPhones(cfg.PhonesFile, nil)
	parityOK(t, err)
	t.Cleanup(stop)
	control.phones = reg
	server := newInputServer(control)
	tlsCfg, err := serverTLS(cfg)
	parityOK(t, err)
	ln := tlsLoopback(t, tlsCfg)
	peer.control = ln.Addr().(*net.TCPAddr).Port
	t.Cleanup(func() { ln.Close(); server.close() })
	go server.serve(ln)
	return func() {
		until := time.Now().Add(time.Second)
		for {
			if _, err := os.Stat(marker); err == nil {
				return
			}
			if time.Now().After(until) {
				t.Fatal("Go did not release held mouse, key and modifier")
			}
			time.Sleep(5 * time.Millisecond)
		}
	}
}

func rustInputPeer(t *testing.T, cfg *config, peer *tlsPeer, dir, bin string) func() {
	t.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	t.Cleanup(cancel)
	cmd := exec.CommandContext(ctx, bin, cfg.TLSCert, cfg.TLSKey, cfg.PhonesFile)
	cmd.Dir = dir
	cmd.Env = []string{"HOME=" + dir}
	stdin, err := cmd.StdinPipe()
	parityOK(t, err)
	stdout, err := cmd.StdoutPipe()
	parityOK(t, err)
	parityOK(t, cmd.Start())
	t.Cleanup(func() {
		stdin.Close()
		if err := cmd.Wait(); err != nil {
			t.Errorf("Rust input fixture exited: %v", err)
		}
	})
	_, err = fmt.Fprintln(stdin, cfg.InputToken)
	parityOK(t, err)
	var tag string
	out := bufio.NewReader(stdout)
	_, err = fmt.Fscanln(out, &tag, &peer.control)
	parityOK(t, err)
	if tag != "ready" || peer.control <= 0 || peer.control > 65535 || peer.control >= 47225 && peer.control <= 47230 {
		t.Fatal("invalid Rust fixture startup")
	}
	return func() {
		// One CLOSE, four malformed sessions and one credential change.
		for i := 0; i < 7; i++ {
			var keys, buttons int
			_, err := fmt.Fscanln(out, &tag, &keys, &buttons)
			parityOK(t, err)
			want := 0
			if i == 6 {
				want = 1
			}
			if tag != "released" || keys != want || buttons != want {
				t.Fatalf("incorrect teardown %d", i)
			}
		}
	}
}
