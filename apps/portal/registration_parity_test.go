//go:build linux

package main

import (
	"crypto/tls"
	"io"
	"os"
	"strings"
	"testing"
)

// Everything including the ACL and test registry is disposable. Port 12345
// is an advertised value only. Neither fixture starts an input listener.
func TestReceiverRegistration(t *testing.T) {
	for _, backend := range []string{"Go", "Rust"} {
		for _, test := range []struct {
			name       string
			input, ack bool
		}{
			{"mic", false, true}, {"input", true, true}, {"lost-receipt", true, false},
		} {
			t.Run(backend+"/"+test.name, func(t *testing.T) {
				rust := ""
				if backend == "Rust" {
					rust = os.Getenv("PORTAL_RUST_MANAGED_PROBE")
					if rust == "" {
						t.Skip("set PORTAL_RUST_MANAGED_PROBE to the managed tls_probe example")
					}
				}
				cfg := testPhoneConfig(t)
				cfg.Input = true
				cfg.InputToken = fixtureInputToken
				cfg.InputListen = []string{"127.0.0.1:12345"}
				cfg.InputAllow = []string{"127.0.0.2"}
				mode := "--issue-mic"
				if test.input {
					cfg.InputAllow = []string{"127.0.0.1"}
					mode = "--issue"
				}
				p := startTLS(t, cfg, "unused", rust, mode)
				p.redeem(strings.Repeat("x", 64), "invalid", "")
				empty, err := readPhones(cfg.PhonesFile)
				parityOK(t, err)
				if len(empty.Phones) != 0 {
					t.Fatal("rejected claim issued a phone")
				}
				reply := p.claim(p.code, "ok", test.ack)
				if int(reply.Port) != p.control || len(reply.Token) != 32 || !strings.HasPrefix(reply.Token, "vp1_") {
					t.Fatal("wrong microphone credential")
				}
				if test.input {
					if reply.InputPort != 12345 || !validPhoneHex(reply.InputToken, 32) || reply.InputToken == fixtureInputToken {
						t.Fatal("wrong input credential")
					}
				} else if reply.InputPort != 0 || reply.InputToken != "" {
					t.Fatal("input issued to denied route")
				}
				p.redeem(p.code, "used", "")
				book, err := readPhones(cfg.PhonesFile)
				parityOK(t, err)
				id := phoneHash("id", reply.Token)[:16]
				if len(book.Phones) != 1 || book.Phones[0].ID != id || book.Phones[0].Name != "Phone "+id[:6] || (book.Phones[0].Input != "") != test.input {
					t.Fatal("wrong persisted phone")
				}
				reference := &phoneRegistry{path: cfg.PhonesFile}
				mic, ok := reference.authorize(tok(reply.Token), tok(cfg.Token), false)
				if !ok || mic == nil {
					t.Fatal("reference refused paired phone")
				}
				if test.input {
					keys, ok := reference.authorize(tok(reply.InputToken), tok(cfg.InputToken), true)
					if !ok || keys != mic {
						t.Fatal("paired input belongs to different phone")
					}
				}
				p.health(reply.Token, tls.VersionTLS13, 0)
				parityOK(t, managePhones(cfg.PhonesFile, "remove-phone", id, "", io.Discard))
				p.health(reply.Token, tls.VersionTLS13, 2)
				parityOK(t, reference.reload())
				if mic.valid() {
					t.Fatal("reference retained revoked registration")
				}
			})
		}
	}
}
