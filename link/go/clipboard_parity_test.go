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
	"strings"
	"testing"
	"time"
)

type clipboardCounts struct {
	copies, pastes, method, bytes int
}

type clipboardFixture struct {
	*tlsPeer
	start  func(disabled bool)
	pause  func()
	resume func()
	counts func() clipboardCounts
}

// Drive the same VPCL bytes through the real control TLS endpoint on both
// implementations. The only clipboard adapters here are in-memory callbacks.
func TestReceiverClipboardParity(t *testing.T) {
	bin := os.Getenv("VOICEPORTAL_RUST_CLIPBOARD_PROBE")
	if bin == "" {
		t.Skip("set VOICEPORTAL_RUST_CLIPBOARD_PROBE to absolute clipboard_probe path")
	}
	if !filepath.IsAbs(bin) {
		t.Fatal("expected absolute clipboard_probe path")
	}
	for _, target := range []string{"go", "rust"} {
		t.Run(target, func(t *testing.T) {
			cfg := testPhoneConfig(t)
			cfg.Clipboard = true
			cfg.PasteMethod = pasteCtrlShiftV
			cfg.InputToken = fixtureInputToken
			id, audio, input, err := issuePhone(&cfg, "Test", true)
			parityOK(t, err)
			dir := t.TempDir()
			pin, err := provisionIdentity(dir)
			parityOK(t, err)
			cfg.TLSCert = filepath.Join(dir, "server-cert.pem")
			cfg.TLSKey = filepath.Join(dir, "server-key.pem")
			peer := &tlsPeer{T: t, client: &tls.Config{InsecureSkipVerify: true, VerifyConnection: func(state tls.ConnectionState) error {
				if len(state.PeerCertificates) > 0 && fmt.Sprintf("%x", sha256.Sum256(state.PeerCertificates[0].RawSubjectPublicKeyInfo)) == pin {
					return nil
				}
				return errors.New("unexpected clipboard fixture identity")
			}}}
			f := &clipboardFixture{tlsPeer: peer}
			if target == "go" {
				f.goClipboard(cfg)
			} else {
				f.rustClipboard(cfg, dir, bin)
			}
			check := func(frame []byte, disabled, pause bool, want byte, counts clipboardCounts) {
				t.Helper()
				f.start(disabled)
				c := peer.connect(peer.control, tls.VersionTLS13)
				defer c.Close()
				for _, part := range [][]byte{frame[:3], frame[3:44], frame[44:]} {
					if len(part) > 0 {
						_, err := c.Write(part)
						parityOK(t, err)
					}
				}
				if pause {
					f.pause()
					parityOK(t, managePhones(cfg.PhonesFile, "remove-phone", id, "", io.Discard))
					f.resume()
				}
				var status [1]byte
				_, err := io.ReadFull(c, status[:])
				parityOK(t, err)
				if status[0] != want {
					t.Fatalf("clipboard status %d, want %d", status[0], want)
				}
				if got := f.counts(); got != counts {
					t.Fatalf("operation counts %+v, want %+v", got, counts)
				}
			}
			frame := func(m pasteMethod, token, text string) []byte { return frameBytes(t, m, token, text) }
			// Header-only failures must be returned before the body is read.
			check(frame(pasteDefault, input, "x")[:44], false, false, clipAuth, clipboardCounts{})
			check(frame(pasteDefault, audio, "x")[:44], true, false, clipDisabled, clipboardCounts{})
			malformed := frame(pasteDefault, audio, "x")
			malformed[44] = 0
			check(malformed, false, false, clipMalformed, clipboardCounts{})
			long := frame(pasteDefault, audio, "x")[:44]
			long[9] = 0x10
			check(long, false, false, clipTooLarge, clipboardCounts{})
			check(frame(pasteNone, cfg.Token, ""), false, false, clipOK, clipboardCounts{copies: 1})
			for _, method := range []pasteMethod{pasteDefault, pasteCtrlV, pasteCtrlShiftV, pasteCtrlInsert, pastePlainP} {
				actual := method
				if method == pasteDefault {
					actual = cfg.PasteMethod
				}
				check(frame(method, audio, "text"), false, false, clipOK, clipboardCounts{1, 1, int(actual), 0})
			}
			check(frame(pasteType, audio, strings.Repeat("🌊", 33)), false, false, clipOK, clipboardCounts{1, 2, 5, 132})
			check(frame(pasteType, audio, strings.Repeat("x", 4097)), false, false, clipPasteFailed, clipboardCounts{copies: 1})
			check(frame(pasteCtrlV, audio, "fail-copy"), false, false, clipSetFailed, clipboardCounts{copies: 1})
			check(frame(pasteCtrlV, audio, "fail-paste"), false, false, clipPasteFailed, clipboardCounts{1, 1, 1, 0})
			check(frame(pasteCtrlV, audio, "pause-copy"), false, true, clipPasteFailed, clipboardCounts{copies: 1})
			check(frame(pasteCtrlV, audio, "x")[:44], false, false, clipAuth, clipboardCounts{})
		})
	}
}

func (f *clipboardFixture) goClipboard(cfg config) {
	t := f.T
	tlsCfg, err := serverTLS(&cfg)
	parityOK(t, err)
	ln := tlsLoopback(t, tlsCfg)
	f.control = ln.Addr().(*net.TCPAddr).Port
	copied, resume := make(chan struct{}, 1), make(chan struct{}, 1)
	done := make(chan clipboardCounts, 1)
	var counts clipboardCounts
	var fail bool
	dt, _, _ := fakeDesktop(&cfg, "xclip", "xdotool")
	server := serverFor(&cfg, dt, cfg.Token)
	server.phones = &phoneRegistry{path: cfg.PhonesFile}
	dt.run = func(_ context.Context, cmd command, _ map[string]string, text []byte) ([]byte, error) {
		switch filepath.Base(cmd.argv[0]) {
		case "xclip":
			counts.copies++
			fail = string(text) == "fail-paste"
			switch string(text) {
			case "fail-copy":
				return nil, errors.New("synthetic failure")
			case "pause-copy":
				copied <- struct{}{}
				select {
				case <-resume:
					return nil, server.phones.reload()
				case <-time.After(3 * time.Second):
					return nil, errors.New("timeout")
				}
			}
		case "xdotool":
			counts.pastes++
			counts.bytes += len(text)
			if cmd.argv[1] == "type" {
				counts.method = int(pasteType)
			} else {
				counts.method = map[string]int{"ctrl+v": 1, "ctrl+shift+v": 2, "ctrl+Insert": 3, "p": 4}[cmd.argv[len(cmd.argv)-1]]
			}
			if fail {
				return nil, errors.New("synthetic failure")
			}
		default:
			return nil, errors.New("unexpected command")
		}
		return nil, nil
	}
	f.start = func(disabled bool) {
		cfg.Clipboard = !disabled
		counts = clipboardCounts{}
		go func() {
			c, err := ln.Accept()
			if err == nil {
				server.handle(c)
			}
			done <- counts
		}()
	}
	f.counts = func() clipboardCounts {
		select {
		case result := <-done:
			return result
		case <-time.After(3 * time.Second):
			t.Fatal("Go fixture stalled")
			return clipboardCounts{}
		}
	}
	f.pause = func() {
		select {
		case <-copied:
		case <-time.After(3 * time.Second):
			t.Fatal("copy did not start")
		}
	}
	f.resume = func() { resume <- struct{}{} }
}

func (f *clipboardFixture) rustClipboard(cfg config, dir, bin string) {
	t := f.T
	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
	t.Cleanup(cancel)
	cmd := exec.CommandContext(ctx, bin, cfg.TLSCert, cfg.TLSKey, cfg.PhonesFile)
	cmd.Dir = dir
	cmd.Env = []string{"HOME=" + dir}
	in, err := cmd.StdinPipe()
	parityOK(t, err)
	output, err := cmd.StdoutPipe()
	parityOK(t, err)
	out := bufio.NewReader(output)
	parityOK(t, cmd.Start())
	t.Cleanup(func() {
		in.Close()
		if err := cmd.Wait(); err != nil {
			t.Errorf("Rust clipboard fixture exited: %v", err)
		}
	})
	send := func(s string) { _, err := fmt.Fprintln(in, s); parityOK(t, err) }
	read := func(tag string, fields ...any) {
		var got string
		_, err := fmt.Fscanln(out, append([]any{&got}, fields...)...)
		parityOK(t, err)
		if got != tag {
			t.Fatal("unexpected clipboard fixture output")
		}
	}
	send(cfg.Token)
	read("ready", &f.control)
	if f.control < 1 || f.control > 65535 || f.control >= 47225 && f.control <= 47230 {
		t.Fatal("unsafe clipboard fixture port")
	}
	f.start = func(disabled bool) {
		if disabled {
			send("disabled")
		} else {
			send("run")
		}
	}
	f.counts = func() clipboardCounts {
		var c clipboardCounts
		read("counts", &c.copies, &c.pastes, &c.method, &c.bytes)
		return c
	}
	f.pause = func() { read("copied") }
	f.resume = func() { send("resume") }
}
