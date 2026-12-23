//go:build linux

package main

import (
	"bufio"
	"bytes"
	"context"
	"crypto/sha256"
	"crypto/tls"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"
)

// Same fixture for both implementations. Generate a private TLS identity and
// pre-issue one valid phone so neither offer needs access to a real service.
type tlsPeer struct {
	*testing.T
	control, pair int
	code, pin     string
	client        *tls.Config
}

func tlsLoopback(t *testing.T, server *tls.Config) net.Listener {
	t.Helper()
	for {
		ln, err := tls.Listen("tcp4", "127.0.0.1:0", server)
		parityOK(t, err)
		port := ln.Addr().(*net.TCPAddr).Port
		if port < 47225 || port > 47230 {
			t.Cleanup(func() { ln.Close() })
			return ln
		}
		ln.Close()
	}
}

func newTLSPeer(t *testing.T, cfg config, issued, rust string) *tlsPeer {
	t.Helper()
	return startTLS(t, cfg, issued, rust, "")
}

func fixturePeer(t *testing.T, cfg *config) *tlsPeer {
	t.Helper()
	dir := t.TempDir()
	pin, err := provisionIdentity(dir)
	parityOK(t, err)
	cfg.TLSCert = filepath.Join(dir, "server-cert.pem")
	cfg.TLSKey = filepath.Join(dir, "server-key.pem")
	cfg.Clipboard = false
	cfg.SourceName = "fixture"
	p := &tlsPeer{T: t, pin: pin}
	// As in the app, verify the SPKI provisioned out of band instead of DNS.
	p.client = &tls.Config{MinVersion: tls.VersionTLS12, InsecureSkipVerify: true, VerifyConnection: func(cs tls.ConnectionState) error {
		if len(cs.PeerCertificates) > 0 && fmt.Sprintf("%x", sha256.Sum256(cs.PeerCertificates[0].RawSubjectPublicKeyInfo)) == pin {
			return nil
		}
		return errors.New("unexpected fixture identity")
	}}
	return p
}

func startTLS(t *testing.T, cfg config, issued, rust, mode string) *tlsPeer {
	t.Helper()
	p := fixturePeer(t, &cfg)
	dir := filepath.Dir(cfg.TLSCert)
	if rust != "" {
		if !filepath.IsAbs(rust) {
			t.Fatal("Rust probe must have an absolute path")
		}
		args := []string{cfg.TLSCert, cfg.TLSKey, cfg.PhonesFile}
		if mode != "" {
			args = append(args, mode)
		} else if !cfg.Health {
			args = append(args, "--disabled")
		}
		ctx, cancel := context.WithTimeout(context.Background(), 25*time.Second)
		t.Cleanup(cancel)
		cmd := exec.CommandContext(ctx, rust, args...)
		cmd.Dir = dir
		cmd.Env = []string{"HOME=" + dir}
		in, err := cmd.StdinPipe()
		parityOK(t, err)
		out, err := cmd.StdoutPipe()
		parityOK(t, err)
		parityOK(t, cmd.Start())
		t.Cleanup(func() {
			in.Close()
			if err := cmd.Wait(); err != nil {
				t.Errorf("Rust probe exit: %v", err)
			}
		})
		_, err = fmt.Fprintf(in, "%x %x %x\n", cfg.Token, fixtureInputToken, issued)
		parityOK(t, err)
		var ready string
		if _, err = fmt.Fscanln(bufio.NewReader(out), &ready, &p.control, &p.pair, &p.code); err != nil || ready != "ready" {
			t.Fatal("Rust TLS fixture did not start")
		}
	} else {
		server, err := serverTLS(&cfg)
		parityOK(t, err)
		control, pair := tlsLoopback(t, server), tlsLoopback(t, server)
		p.control = control.Addr().(*net.TCPAddr).Port
		p.pair = pair.Addr().(*net.TCPAddr).Port
		s := newClipServer(&cfg, tok(cfg.Token), nil)
		s.health.state("listening", "running", "ready")
		s.phones = &phoneRegistry{path: cfg.PhonesFile}
		go s.serve(control)
		pairConfig := cfg
		if mode == "" {
			pairConfig.PhonesFile = ""
			pairConfig.Token = issued
		}
		pairConfig.Listen = control.Addr().String()
		offer, err := newPairOffer(&pairConfig)
		parityOK(t, err)
		p.code = string(offer.code[:])
		go func() {
			for {
				c, err := pair.Accept()
				if err != nil {
					return
				}
				go offer.handle(c)
			}
		}()
	}
	if !validPhoneHex(p.code, 64) || p.control == p.pair {
		t.Fatal("invalid test offer")
	}
	for _, port := range []int{p.control, p.pair} {
		if port < 1 || port > 65535 || (port >= 47225 && port <= 47230) {
			t.Fatal("unsafe fixture port")
		}
	}
	return p
}

func (p *tlsPeer) connect(port int, version uint16) *tls.Conn {
	p.Helper()
	cfg := p.client.Clone()
	cfg.MinVersion = version
	cfg.MaxVersion = version
	c, err := tls.DialWithDialer(&net.Dialer{Timeout: 3 * time.Second}, "tcp4", "127.0.0.1:"+strconv.Itoa(port), cfg)
	parityOK(p.T, err)
	parityOK(p.T, c.SetDeadline(time.Now().Add(3*time.Second)))
	return c
}

func (p *tlsPeer) health(token string, version uint16, want byte) {
	p.Helper()
	c := p.connect(p.control, version)
	defer c.Close()
	frame := portalFrame(portalHealth, token, make([]byte, 8))
	for _, part := range [][]byte{frame[:3], frame[3:44], frame[44:]} {
		_, err := c.Write(part)
		parityOK(p.T, err)
	}
	st, body := portalResponse(p.T, c, portalHealth)
	if st != want {
		p.Fatalf("HEALTH status %d, want %d", st, want)
	}
	if st == 0 {
		p.idleSnapshot(body)
		return
	}
	message := map[byte]string{2: "health authentication/protocol rejected", 3: "health disabled"}
	if len(body) != 1 || body["message"] != message[st] {
		p.Fatal("unexpected health error response")
	}
}

func (p *tlsPeer) idleSnapshot(body map[string]any) {
	p.Helper()
	audio, ok := body["audio"].(map[string]any)
	if !ok || audio["token_accepted"] != true || audio["source_name"] != "fixture" || audio["rate"] != float64(48000) || audio["channels"] != float64(1) {
		p.Fatal("unexpected health snapshot")
	}
	for key, value := range map[string]string{
		"udp": "listening", "receive_loop": "running", "output": "ready",
		"received_total": "0", "written_total": "0", "late_total": "0", "dropped_total": "0",
	} {
		if audio[key] != value {
			p.Fatalf("unexpected idle health field %s", key)
		}
	}
}

func (p *tlsPeer) redeem(code, want, issued string) {
	p.Helper()
	reply := p.claim(code, want, true)
	if want == "ok" && (reply.Token != issued || int(reply.Port) != p.control || reply.InputToken != "" || reply.InputPort != 0) {
		p.Fatal("unexpected pairing credentials")
	}
}

func (p *tlsPeer) claim(code, want string, ack bool) pairReply {
	p.Helper()
	c := p.connect(p.pair, tls.VersionTLS13)
	defer c.Close()
	for _, part := range []string{"VPP1", code[:3], code[3:]} {
		_, err := io.WriteString(c, part)
		parityOK(p.T, err)
	}
	var h [8]byte
	_, err := io.ReadFull(c, h[:])
	parityOK(p.T, err)
	n := binary.BigEndian.Uint32(h[4:])
	if string(h[:4]) != "VPR1" || n < 2 || n > 4096 {
		p.Fatal("bad pairing header")
	}
	data := make([]byte, n)
	_, err = io.ReadFull(c, data)
	parityOK(p.T, err)
	var reply pairReply
	dec := json.NewDecoder(bytes.NewReader(data))
	dec.DisallowUnknownFields()
	if dec.Decode(&reply) != nil || dec.Decode(new(any)) != io.EOF || reply.Status != want {
		p.Fatal("wrong pairing response")
	}
	if want != "ok" {
		if string(data) != `{"status":"`+want+`"}` {
			p.Fatal("extra rejection fields")
		}
		return reply
	}
	if ack {
		_, err = io.WriteString(c, "VPA1")
		parityOK(p.T, err)
	}
	return reply
}

func TestReceiverTLSParity(t *testing.T) {
	for _, backend := range []string{"Go", "Rust"} {
		t.Run(backend, func(t *testing.T) {
			rust := ""
			if backend == "Rust" {
				rust = os.Getenv("PORTAL_RUST_TLS_PROBE")
				if rust == "" {
					t.Skip("set PORTAL_RUST_TLS_PROBE to the Rust tls_probe example")
				}
			}
			cfg := testPhoneConfig(t)
			id, issued, input, err := issuePhone(&cfg, "TLS fixture", true)
			parityOK(t, err)
			p := newTLSPeer(t, cfg, issued, rust)
			for _, v := range []uint16{tls.VersionTLS12, tls.VersionTLS13} {
				p.health(cfg.Token, v, 0)
				p.health(issued, v, 0)
				p.health(input, v, 2)
			}
			// A phone may abandon a secondary route after its handshake.
			abandoned := p.connect(p.pair, tls.VersionTLS12)
			_, err = io.WriteString(abandoned, "VPP1")
			parityOK(t, err)
			abandoned.Close()
			wrong := strings.Repeat("x", 64)
			for range 4 {
				p.redeem(wrong, "invalid", "")
			}
			p.redeem(p.code, "ok", issued)
			p.redeem(p.code, "used", "")
			p.health(issued, tls.VersionTLS13, 0)
			if client := os.Getenv("PORTAL_KOTLIN_HEALTH"); client != "" {
				p.checkKotlin(client, issued)
			}
			parityOK(t, managePhones(cfg.PhonesFile, "remove-phone", id, "", io.Discard))
			p.health(issued, tls.VersionTLS13, 2)
			p.health(cfg.Token, tls.VersionTLS13, 0)
			cfg.Health = false
			locked := newTLSPeer(t, cfg, issued, rust)
			locked.health(cfg.Token, tls.VersionTLS13, 3)
			locked.health(issued, tls.VersionTLS13, 2)
			for range 5 {
				locked.redeem(wrong, "invalid", "")
			}
			locked.redeem(locked.code, "invalid", "")
		})
	}
}

func (p *tlsPeer) checkKotlin(bin, issued string) {
	p.Helper()
	if !filepath.IsAbs(bin) {
		p.Fatal("Kotlin probe must have an absolute path")
	}
	ctx, cancel := context.WithTimeout(p.Context(), 10*time.Second)
	defer cancel()
	cmd := exec.CommandContext(ctx, bin)
	cmd.Dir = p.TempDir()
	cmd.Env = []string{"HOME=" + cmd.Dir}
	cmd.Stdin = strings.NewReader(fmt.Sprintf("%d\n%s\n%s\n", p.control, p.pin, hex.EncodeToString([]byte(issued))))
	out, err := cmd.Output()
	if err != nil {
		p.Fatalf("Android pinned TLS client: %v", err)
	}
	var snapshot map[string]any
	if json.Unmarshal(out, &snapshot) != nil {
		p.Fatal("Android client did not return a health snapshot")
	}
	p.idleSnapshot(snapshot)
}
