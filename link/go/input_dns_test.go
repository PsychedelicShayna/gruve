package main

import (
	"context"
	"crypto/sha256"
	"crypto/subtle"
	"crypto/tls"
	"encoding/binary"
	"encoding/hex"
	"errors"
	"net"
	"net/netip"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"
)

const inputDNSFixtureName = "phone.input.invalid"

// This is a local wire-protocol DNS server, not a replacement LookupNetIP.
// The real Go resolver issues independent A/AAAA queries through its Dial hook.
type inputDNSFixture struct {
	conn      net.PacketConn
	mu        sync.Mutex
	addresses []netip.Addr
	rcode     uint16
	drop      bool
}

func startInputDNSFixture(t *testing.T) (*inputDNSFixture, *net.Resolver) {
	t.Helper()
	conn, err := net.ListenPacket("udp4", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	fixture := &inputDNSFixture{conn: conn}
	t.Cleanup(func() { conn.Close() })
	go func() {
		var packet [4096]byte
		for {
			n, peer, err := conn.ReadFrom(packet[:])
			if err != nil {
				return
			}
			if response := fixture.response(packet[:n]); response != nil {
				_, _ = conn.WriteTo(response, peer)
			}
		}
	}()
	resolver := &net.Resolver{PreferGo: true, Dial: func(ctx context.Context, network, _ string) (net.Conn, error) {
		return (&net.Dialer{}).DialContext(ctx, network, conn.LocalAddr().String())
	}}
	return fixture, resolver
}

func (d *inputDNSFixture) set(addresses []netip.Addr, rcode uint16, drop bool) {
	d.mu.Lock()
	defer d.mu.Unlock()
	d.addresses = append([]netip.Addr(nil), addresses...)
	d.rcode, d.drop = rcode, drop
}

func (d *inputDNSFixture) response(query []byte) []byte {
	if len(query) < 12 || binary.BigEndian.Uint16(query[4:6]) != 1 {
		return nil
	}
	position := 12
	var labels []string
	for {
		if position >= len(query) {
			return nil
		}
		n := int(query[position])
		position++
		if n == 0 {
			break
		}
		if n > 63 || position+n > len(query) {
			return nil
		}
		labels = append(labels, string(query[position:position+n]))
		position += n
	}
	if position+4 > len(query) {
		return nil
	}
	qtype := binary.BigEndian.Uint16(query[position : position+2])
	questionEnd := position + 4
	d.mu.Lock()
	addresses, rcode, drop := d.addresses, d.rcode, d.drop
	d.mu.Unlock()
	if drop {
		return nil
	}
	if strings.ToLower(strings.Join(labels, ".")) != inputDNSFixtureName {
		rcode = 3 // NXDOMAIN for any search-domain expansion or other name.
	}
	response := append([]byte(nil), query[:questionEnd]...)
	binary.BigEndian.PutUint16(response[2:4], 0x8180|rcode)
	binary.BigEndian.PutUint16(response[6:8], 0)
	binary.BigEndian.PutUint16(response[8:10], 0)
	binary.BigEndian.PutUint16(response[10:12], 0)
	if rcode != 0 {
		return response
	}
	var answers uint16
	for _, address := range addresses {
		var data []byte
		if qtype == 1 && address.Is4() {
			ip := address.As4()
			data = ip[:]
		} else if qtype == 28 && address.Is6() {
			ip := address.As16()
			data = ip[:]
		} else {
			continue
		}
		// Compressed owner name, IN class, zero TTL: the next connection must
		// observe the fixture's current addresses rather than a DNS TTL cache.
		response = append(response, 0xc0, 0x0c, byte(qtype>>8), byte(qtype), 0, 1, 0, 0, 0, 0, 0, byte(len(data)))
		response = append(response, data...)
		answers++
	}
	binary.BigEndian.PutUint16(response[6:8], answers)
	return response
}

func inputDNSTLSIdentity(t *testing.T) (*tls.Config, *tls.Config) {
	t.Helper()
	dir := t.TempDir()
	pin, err := provisionIdentity(dir)
	if err != nil {
		t.Fatal(err)
	}
	cfg := defaultConfig()
	cfg.Token = "dns-fixture-transport-token"
	cfg.TLSCert, cfg.TLSKey = filepath.Join(dir, "server-cert.pem"), filepath.Join(dir, "server-key.pem")
	server, err := serverTLS(&cfg)
	if err != nil {
		t.Fatal(err)
	}
	expected, err := hex.DecodeString(pin)
	if err != nil {
		t.Fatal(err)
	}
	client := &tls.Config{MinVersion: tls.VersionTLS12, InsecureSkipVerify: true, VerifyConnection: func(cs tls.ConnectionState) error {
		if len(cs.PeerCertificates) == 0 {
			return errors.New("missing pinned certificate")
		}
		sum := sha256.Sum256(cs.PeerCertificates[0].RawSubjectPublicKeyInfo)
		if subtle.ConstantTimeCompare(sum[:], expected) != 1 {
			return errors.New("pin mismatch")
		}
		return nil
	}}
	return server, client
}

func TestInputDNSRecoveryRealX11(t *testing.T) {
	x := startScratchX(t)
	fixture, resolver := startInputDNSFixture(t)
	cfg := defaultConfig()
	if err := cfg.set("input_allow", inputDNSFixtureName+",127.0.0.4"); err != nil {
		t.Fatal(err)
	}
	cfg.InputToken = fixtureInputToken
	cfg.SessionDisplay = x.display
	server := newInputServer(newClipServer(&cfg, [32]byte{}, newDesktop(&cfg)))
	server.sourceResolver = resolver
	serverTLSConfig, clientTLSConfig := inputDNSTLSIdentity(t)
	ipv4, err := tls.Listen("tcp4", "127.0.0.1:0", serverTLSConfig)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { ipv4.Close(); server.close() })
	ipv6, err := tls.Listen("tcp6", "[::1]:0", serverTLSConfig)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { ipv6.Close() })
	go server.serve(ipv4)
	go server.serve(ipv6)

	dial := func(listener net.Listener, source string, identity *tls.Config) (*tls.Conn, error) {
		c, err := tls.DialWithDialer(&net.Dialer{Timeout: 4 * time.Second, LocalAddr: &net.TCPAddr{IP: net.ParseIP(source)}}, "tcp", listener.Addr().String(), identity)
		if err == nil {
			c.SetDeadline(time.Now().Add(4 * time.Second))
		}
		return c, err
	}
	send := func(c net.Conn, op byte, token string, body []byte) byte {
		t.Helper()
		if _, err := c.Write(portalFrame(op, token, body)); err != nil {
			t.Fatal(err)
		}
		status, _ := portalResponse(t, c, op)
		return status
	}
	reject := func(listener net.Listener, source string) {
		t.Helper()
		if c, err := dial(listener, source, clientTLSConfig); err == nil {
			c.Close()
			t.Fatalf("unlisted source %s reached TLS", source)
		}
	}
	open := func(listener net.Listener, source string) net.Conn {
		t.Helper()
		until := time.Now().Add(3 * time.Second)
		for {
			c, err := dial(listener, source, clientTLSConfig)
			if err != nil {
				t.Fatalf("pinned TLS from %s: %v", source, err)
			}
			status := send(c, portalOpen, cfg.InputToken, nil)
			if status == clipOK {
				t.Cleanup(func() { c.Close() })
				return c
			}
			c.Close()
			if status != clipBusy || time.Now().After(until) {
				t.Fatalf("OPEN from %s after reconnect: status %d", source, status)
			}
			time.Sleep(10 * time.Millisecond)
		}
	}
	var expectedKeys []string
	key := func(c net.Conn, code byte, name string) {
		t.Helper()
		if status := send(c, portalKey, cfg.InputToken, []byte{0, code, 0, 0}); status != clipOK {
			t.Fatalf("KEY after DNS change: status %d", status)
		}
		expectedKeys = append(expectedKeys, name)
		if keys := x.waitKeys(t, len(expectedKeys)); strings.Join(keys, " ") != strings.Join(expectedKeys, " ") {
			t.Fatalf("private X11 received %v, want %v", keys, expectedKeys)
		}
	}

	// No first good answer: both a successful-empty and a failed lookup close
	// the TCP connection before TLS. The literal allow entry is independent.
	fixture.set(nil, 0, false)
	reject(ipv4, "127.0.0.1")
	fixture.set(nil, 2, false) // SERVFAIL
	reject(ipv4, "127.0.0.1")
	literal := open(ipv4, "127.0.0.4")
	key(literal, 1, "a")
	literal.Close()

	fixture.set([]netip.Addr{netip.MustParseAddr("127.0.0.1"), netip.MustParseAddr("::1")}, 0, false)
	reject(ipv4, "127.0.0.3")
	first := open(ipv4, "127.0.0.1")
	key(first, 2, "b")
	first.Close() // Abrupt network drop, not protocol CLOSE.

	fixture.set(nil, 2, false)
	recovered := open(ipv4, "127.0.0.1")
	key(recovered, 3, "c")
	recovered.Close()
	fixture.set(nil, 0, false)
	recovered = open(ipv4, "127.0.0.1")
	key(recovered, 4, "d")
	recovered.Close()
	fixture.set(nil, 0, true) // A blackholed DNS server must not exhaust phone TLS.
	started := time.Now()
	recovered = open(ipv4, "127.0.0.1")
	if elapsed := time.Since(started); elapsed >= 3*time.Second {
		t.Fatalf("cached-source TLS/OPEN took %v with blackholed DNS", elapsed)
	}
	key(recovered, 5, "e")
	recovered.Close()

	// A new successful A answer replaces the old address, rather than growing
	// an ever-permissive union. AAAA still independently authorizes IPv6.
	fixture.set([]netip.Addr{netip.MustParseAddr("127.0.0.2"), netip.MustParseAddr("::1")}, 0, false)
	reject(ipv4, "127.0.0.1")
	wrongPin := clientTLSConfig.Clone()
	wrongPin.VerifyConnection = func(tls.ConnectionState) error { return errors.New("pin mismatch") }
	if c, err := dial(ipv4, "127.0.0.2", wrongPin); err == nil {
		c.Close()
		t.Fatal("source allow-list bypassed pinned TLS")
	}
	unauthorized, err := dial(ipv6, "::1", clientTLSConfig)
	if err != nil {
		t.Fatal(err)
	}
	if status := send(unauthorized, portalOpen, "ffeeddccbbaa99887766554433221100", nil); status != clipAuth {
		t.Fatalf("wrong input token returned status %d", status)
	}
	unauthorized.Close()
	changed := open(ipv4, "127.0.0.2")
	key(changed, 6, "f")

	// Both listeners refresh one race-safe cache, and neither may authenticate
	// a second active input session. Handshakes overlap across IPv4 and IPv6.
	type dialResult struct {
		conn *tls.Conn
		err  error
	}
	results := make(chan dialResult, 2)
	go func() { c, err := dial(ipv4, "127.0.0.2", clientTLSConfig); results <- dialResult{c, err} }()
	go func() { c, err := dial(ipv6, "::1", clientTLSConfig); results <- dialResult{c, err} }()
	for i := 0; i < 2; i++ {
		result := <-results
		if result.err != nil {
			t.Fatal(result.err)
		}
		if status := send(result.conn, portalOpen, cfg.InputToken, nil); status != clipBusy {
			result.conn.Close()
			t.Fatalf("second listener acquired active session: status %d", status)
		}
		result.conn.Close()
	}
	if status := send(changed, portalHeartbeat, cfg.InputToken, nil); status != clipOK {
		t.Fatalf("original session lost ownership: status %d", status)
	}
	changed.Close()
	v6 := open(ipv6, "::1")
	key(v6, 7, "g")
	v6.Close()
	fixture.set([]netip.Addr{netip.MustParseAddr("127.0.0.2")}, 0, false)
	reject(ipv6, "::1") // Successful removal of AAAA also revokes that peer.
	literal = open(ipv4, "127.0.0.4")
	key(literal, 8, "h")
	literal.Close()
}
