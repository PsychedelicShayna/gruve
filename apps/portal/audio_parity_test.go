//go:build linux

package main

import (
	"bufio"
	"bytes"
	"context"
	"crypto/sha256"
	"crypto/tls"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"syscall"
	"testing"
	"time"
)

// A synthetic phone uses real pinned TLS and a fresh UDP socket. Compare
// only the sequence, length and digest of each frame the receiver delivered.
type audioPeer struct {
	*tlsPeer
	phone  *net.UDPConn
	result func() string
}

func audioFixture(t *testing.T, cfg config, rust string) *audioPeer {
	t.Helper()
	p := &audioPeer{tlsPeer: fixturePeer(t, &cfg)}
	if rust == "" {
		p.reference(cfg)
	} else {
		if !filepath.IsAbs(rust) {
			t.Fatal("audio probe must be absolute")
		}
		ctx, cancel := context.WithTimeout(context.Background(), 25*time.Second)
		t.Cleanup(cancel)
		cmd := exec.CommandContext(ctx, rust, cfg.TLSCert, cfg.TLSKey, cfg.PhonesFile)
		cmd.Dir = filepath.Dir(cfg.TLSCert)
		cmd.Env = []string{"HOME=" + cmd.Dir}
		in, err := cmd.StdinPipe()
		parityOK(t, err)
		out, err := cmd.StdoutPipe()
		parityOK(t, err)
		parityOK(t, cmd.Start())
		t.Cleanup(func() {
			in.Close()
			if err := cmd.Wait(); err != nil {
				t.Errorf("audio fixture exit: %v", err)
			}
		})
		_, err = fmt.Fprintf(in, "%x\n", cfg.Token)
		parityOK(t, err)
		r := bufio.NewReader(out)
		var ready string
		if _, err := fmt.Fscanln(r, &ready, &p.control); err != nil || ready != "ready" {
			t.Fatal("audio fixture did not start")
		}
		p.result = func() string {
			line, err := r.ReadString('\n')
			parityOK(t, err)
			return strings.TrimSpace(line)
		}
	}
	if p.control < 1 || p.control > 65535 || (p.control >= 47225 && p.control <= 47230) {
		t.Fatal("unexpected audio port")
	}
	conn, err := net.DialUDP("udp4", nil, &net.UDPAddr{IP: net.IPv4(127, 0, 0, 1), Port: p.control})
	parityOK(t, err)
	t.Cleanup(func() { conn.Close() })
	p.phone = conn
	return p
}

// run calls ReadFrom once per datagram. Its next call is a barrier after
// all admission, health accounting and the nonblocking write to our pipe.
type observedUDP struct {
	net.PacketConn
	processed chan struct{}
	started   bool
}

func (u *observedUDP) ReadFrom(b []byte) (int, net.Addr, error) {
	if u.started {
		u.processed <- struct{}{}
	}
	u.started = true
	return u.PacketConn.ReadFrom(b)
}

func (p *audioPeer) reference(cfg config) {
	t := p.T
	server, err := serverTLS(&cfg)
	parityOK(t, err)
	var udp net.PacketConn
	var ln net.Listener
	for range 20 {
		ln = tlsLoopback(t, server)
		udp, err = net.ListenPacket("udp4", ln.Addr().String())
		if err == nil {
			break
		}
		ln.Close()
	}
	parityOK(t, err)
	p.control = ln.Addr().(*net.TCPAddr).Port
	s := newClipServer(&cfg, tok(cfg.Token), nil)
	s.phones = &phoneRegistry{path: cfg.PhonesFile}
	go s.serve(ln)
	r, w, err := os.Pipe()
	parityOK(t, err)
	t.Cleanup(func() { r.Close(); w.Close() })
	rd, wr := int(r.Fd()), int(w.Fd())
	parityOK(t, syscall.SetNonblock(rd, true))
	parityOK(t, syscall.SetNonblock(wr, true))
	conn := &observedUDP{PacketConn: udp, processed: make(chan struct{}, 1)}
	done := make(chan error, 1)
	go func() { done <- run(conn, &pipeSource{fd: wr}, &cfg, &s.sessions, s.health) }()
	t.Cleanup(func() {
		udp.Close()
		select {
		case <-done:
		case <-time.After(2 * time.Second):
			t.Error("reference did not stop")
		}
	})
	p.result = func() string {
		select {
		case <-conn.processed:
		case err := <-done:
			t.Fatalf("reference stopped: %v", err)
		case <-time.After(3 * time.Second):
			t.Fatal("missing UDP result")
		}
		var buf [audioMaxPCM]byte
		n, err := syscall.Read(rd, buf[:])
		if err == syscall.EAGAIN {
			return "rejected"
		}
		parityOK(t, err)
		s.health.mu.Lock()
		seq := s.health.last.seq
		s.health.mu.Unlock()
		return fmt.Sprintf("ok %d %d %x", seq, n, sha256.Sum256(buf[:n]))
	}
}

func (p *audioPeer) grant(token string, want byte) audioGrant {
	p.Helper()
	c := p.connect(p.control, tls.VersionTLS13)
	defer c.Close()
	_, err := c.Write(portalFrame(portalAudio, token, nil))
	parityOK(p.T, err)
	st, body := portalResponse(p.T, c, portalAudio)
	if st != want {
		p.Fatalf("audio status %d, want %d", st, want)
	}
	if st != 0 {
		if len(body) != 1 || body["message"] == nil {
			p.Fatal("unexpected refusal")
		}
		return audioGrant{}
	}
	var g audioGrant
	raw, err := json.Marshal(body)
	parityOK(p.T, err)
	if json.Unmarshal(raw, &g) != nil || !validPhoneHex(g.ID, 32) || !validPhoneHex(g.Key, 64) || !validPhoneHex(g.Prefix, 16) || g.Rate != 48000 || g.Channels != 1 || g.MaxPCM != 1920 || g.Lifetime != 600000 {
		p.Fatal("unexpected AUDIO grant")
	}
	return g
}

func (p *audioPeer) packet(data []byte, seq uint32, pcm []byte) {
	p.Helper()
	_, err := p.phone.Write(data)
	parityOK(p.T, err)
	want := "rejected"
	if pcm != nil {
		want = fmt.Sprintf("ok %d %d %x", seq, len(pcm), sha256.Sum256(pcm))
	}
	if p.result() != want {
		p.Fatalf("unexpected output for sequence %d (wanted delivery=%t)", seq, pcm != nil)
	}
}

func syntheticFrames(t *testing.T, g audioGrant, client string) ([][]byte, [][]byte) {
	t.Helper()
	var encoded bytes.Buffer
	if client != "" {
		if !filepath.IsAbs(client) {
			t.Fatal("Kotlin client must be absolute")
		}
		ctx, cancel := context.WithTimeout(t.Context(), 8*time.Second)
		defer cancel()
		cmd := exec.CommandContext(ctx, client)
		cmd.Dir = t.TempDir()
		cmd.Env = []string{"HOME=" + cmd.Dir}
		cmd.Stdin = strings.NewReader(fmt.Sprintf("%s\n%s\n%s\n%d\n", g.ID, g.Key, g.Prefix, g.Lifetime))
		cmd.Stdout = &encoded
		parityOK(t, cmd.Run())
	}
	var frames, pcm [][]byte
	for seq, n := range []int{2, 960, 1920, 480} {
		data := make([]byte, n)
		for i := range data {
			data[i] = byte(seq*19 + i)
		}
		pcm = append(pcm, data)
		if client != "" {
			b := make([]byte, n+48)
			_, err := io.ReadFull(&encoded, b)
			parityOK(t, err)
			frames = append(frames, b)
		} else {
			frames = append(frames, testSeal(t, g, uint32(seq), data))
		}
	}
	if encoded.Len() != 0 {
		t.Fatal("trailing client bytes")
	}
	return frames, pcm
}

func TestReceiverAudioParity(t *testing.T) {
	for _, backend := range []string{"Go", "Rust"} {
		for _, sender := range []string{"Go", "Android"} {
			t.Run(backend+"/"+sender, func(t *testing.T) {
				var rust, client string
				if backend == "Rust" {
					rust = os.Getenv("PORTAL_RUST_AUDIO_PROBE")
					if rust == "" {
						t.Skip("set PORTAL_RUST_AUDIO_PROBE")
					}
				}
				if sender == "Android" {
					client = os.Getenv("PORTAL_KOTLIN_AUDIO")
					if client == "" {
						t.Skip("set PORTAL_KOTLIN_AUDIO")
					}
				}
				cfg := testPhoneConfig(t)
				id, token, keys, err := issuePhone(&cfg, "Fixture", true)
				parityOK(t, err)
				p := audioFixture(t, cfg, rust)
				p.grant(keys, 2)
				g := p.grant(token, 0)
				frames, pcm := syntheticFrames(t, g, client)
				p.packet(frames[0], 0, pcm[0])
				p.packet(frames[0], 0, nil)
				p.packet(frames[1][:20], 1, nil)
				p.packet(frames[1], 1, pcm[1])
				next := p.grant(token, 0)
				p.packet(frames[2], 2, pcm[2])
				p.packet(testSeal(t, next, 0, pcm[0]), 0, pcm[0])
				p.packet(frames[3], 3, nil)
				p.packet(testSeal(t, next, 2, pcm[2]), 2, pcm[2])
				p.packet(testSeal(t, next, 1, pcm[1]), 1, nil)
				shared := p.grant(cfg.Token, 0)
				p.packet(testSeal(t, shared, 0, pcm[0]), 0, nil)
				parityOK(t, managePhones(cfg.PhonesFile, "remove-phone", id, "", io.Discard))
				p.grant(token, 2) // Both readers have now refreshed.
				p.packet(testSeal(t, next, 3, pcm[3]), 3, nil)
				p.packet(testSeal(t, shared, 1, pcm[1]), 1, pcm[1])
			})
		}
	}
}
