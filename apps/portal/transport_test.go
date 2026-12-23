package main

import (
	"bytes"
	"crypto/sha256"
	"crypto/subtle"
	"crypto/tls"
	"encoding/hex"
	"fmt"
	"io"
	"net"
	"path/filepath"
	"sync"
	"testing"
	"time"
)

const fixtureInputToken = "abcdabcdabcdabcdabcdabcdabcdabcd"

var testTLSClients sync.Map

func testTLSListen(t *testing.T) (net.Listener, error) {
	t.Helper()
	dir := t.TempDir()
	pin, err := provisionIdentity(dir)
	if err != nil {
		return nil, err
	}
	cfg := defaultConfig()
	cfg.Token = "test-transport-token"
	cfg.TLSCert, cfg.TLSKey = filepath.Join(dir, "server-cert.pem"), filepath.Join(dir, "server-key.pem")
	server, err := serverTLS(&cfg)
	if err != nil {
		return nil, err
	}
	ln, err := tls.Listen("tcp", "127.0.0.1:0", server)
	if err != nil {
		return nil, err
	}
	expected, _ := hex.DecodeString(pin)
	// Explicit SPKI verification replaces CA/DNS verification, exactly as on phone.
	client := &tls.Config{MinVersion: tls.VersionTLS12, InsecureSkipVerify: true, VerifyConnection: func(cs tls.ConnectionState) error {
		if len(cs.PeerCertificates) == 0 {
			return fmt.Errorf("no certificate")
		}
		sum := sha256.Sum256(cs.PeerCertificates[0].RawSubjectPublicKeyInfo)
		if subtle.ConstantTimeCompare(sum[:], expected) != 1 {
			return fmt.Errorf("pin mismatch")
		}
		return nil
	}}
	testTLSClients.Store(ln.Addr().String(), client)
	t.Cleanup(func() { ln.Close(); testTLSClients.Delete(ln.Addr().String()) })
	return ln, nil
}
func testTLSDial(t *testing.T, addr string) (net.Conn, error) {
	t.Helper()
	cfg, ok := testTLSClients.Load(addr)
	if !ok {
		return nil, fmt.Errorf("no pinned test identity for %s", addr)
	}
	return tls.DialWithDialer(&net.Dialer{Timeout: 4 * time.Second}, "tcp", addr, cfg.(*tls.Config))
}

type wireCapture struct {
	net.Conn
	sent bytes.Buffer
}

func (c *wireCapture) Write(p []byte) (int, error) { c.sent.Write(p); return c.Conn.Write(p) }

func TestTLSRejectsCleartextWrongPinAndProtectsToken(t *testing.T) {
	cfg := defaultConfig()
	cfg.Token = "test-only-transport-token-123456"
	server := newClipServer(&cfg, tok(cfg.Token), newDesktop(&cfg))
	ln, err := testTLSListen(t)
	if err != nil {
		t.Fatal(err)
	}
	go server.serve(ln)
	raw, err := net.Dial("tcp", ln.Addr().String())
	if err != nil {
		t.Fatal(err)
	}
	raw.SetDeadline(time.Now().Add(time.Second))
	raw.Write(portalFrame(portalHealth, cfg.Token, make([]byte, 8)))
	data, _ := io.ReadAll(raw)
	raw.Close()
	if bytes.Contains(data, []byte("VPCR")) {
		t.Fatal("answered plaintext health")
	}
	trusted, _ := testTLSClients.Load(ln.Addr().String())
	wrong := trusted.(*tls.Config).Clone()
	wrong.VerifyConnection = func(tls.ConnectionState) error { return fmt.Errorf("pin mismatch") }
	if c, err := tls.Dial("tcp", ln.Addr().String(), wrong); err == nil {
		c.Close()
		t.Fatal("accepted wrong pin")
	}
	raw, err = net.Dial("tcp", ln.Addr().String())
	if err != nil {
		t.Fatal(err)
	}
	capture := &wireCapture{Conn: raw}
	secure := tls.Client(capture, trusted.(*tls.Config))
	defer secure.Close()
	secure.SetDeadline(time.Now().Add(3 * time.Second))
	if err := secure.Handshake(); err != nil {
		t.Fatal(err)
	}
	if _, err := secure.Write(portalFrame(portalAudio, cfg.Token, nil)); err != nil {
		t.Fatal(err)
	}
	status, body := portalResponse(t, secure, portalAudio)
	if status != clipOK || body["key"] == nil {
		t.Fatalf("grant rejected: %d", status)
	}
	if bytes.Contains(capture.sent.Bytes(), []byte(cfg.Token)) || bytes.Contains(capture.sent.Bytes(), []byte("VPCT")) {
		t.Fatal("application material appeared in clear on wire")
	}
	c, err := testTLSDial(t, ln.Addr().String())
	if err != nil {
		t.Fatal(err)
	}
	defer c.Close()
	c.Write(portalFrame(portalAudio, "wrong", nil))
	status, _ = portalResponse(t, c, portalAudio)
	if status != clipAuth {
		t.Fatalf("bad encrypted token status=%d", status)
	}
}

func TestTLSIdentityCannotBeOverwritten(t *testing.T) {
	dir := t.TempDir()
	pin, err := provisionIdentity(dir)
	if err != nil {
		t.Fatal(err)
	}
	if len(pin) != 64 {
		t.Fatal("invalid public pin")
	}
	if _, err := provisionIdentity(dir); err == nil {
		t.Fatal("overwrote identity")
	}
	cfg := defaultConfig()
	if _, err := serverTLS(&cfg); err == nil {
		t.Fatal("allowed missing identity/token")
	}
}

func testAudioGrant(t *testing.T, addr, token string) audioGrant {
	t.Helper()
	c, err := testTLSDial(t, addr)
	if err != nil {
		t.Fatal(err)
	}
	defer c.Close()
	c.SetDeadline(time.Now().Add(3 * time.Second))
	c.Write(portalFrame(portalAudio, token, nil))
	status, body := portalResponse(t, c, portalAudio)
	if status != clipOK {
		t.Fatalf("audio grant status=%d", status)
	}
	return audioGrant{ID: body["session_id"].(string), Key: body["key"].(string),
		Prefix: body["nonce_prefix"].(string), Rate: uint32(body["rate"].(float64)),
		Channels: uint8(body["channels"].(float64)), Lifetime: int64(body["expires_in_ms"].(float64)), MaxPCM: int(body["max_pcm"].(float64))}
}
