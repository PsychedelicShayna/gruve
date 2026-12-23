package main

import (
	"crypto/tls"
	"net"
	"strings"
	"testing"
	"time"
)

func TestInputReconnectAfterPeerAddressChangeRealX11(t *testing.T) {
	x := startScratchX(t)
	cfg := defaultConfig()
	if err := cfg.set("input_allow", "127.0.0.1,127.0.0.2"); err != nil {
		t.Fatal(err)
	}
	cfg.InputToken = fixtureInputToken
	cfg.SessionDisplay = x.display
	server := newInputServer(newClipServer(&cfg, [32]byte{}, newDesktop(&cfg)))
	ln, err := testTLSListen(t)
	if err != nil {
		t.Fatal(err)
	}
	defer server.close()
	defer ln.Close()
	go server.serve(ln)
	identity, _ := testTLSClients.Load(ln.Addr().String())
	dial := func(ip string) net.Conn {
		t.Helper()
		c, err := tls.DialWithDialer(&net.Dialer{Timeout: 4 * time.Second, LocalAddr: &net.TCPAddr{IP: net.ParseIP(ip)}}, "tcp", ln.Addr().String(), identity.(*tls.Config))
		if err != nil {
			t.Fatalf("pinned TLS from %s: %v", ip, err)
		}
		c.SetDeadline(time.Now().Add(4 * time.Second))
		return c
	}
	send := func(c net.Conn, op byte, token string, body []byte) byte {
		t.Helper()
		if _, err := c.Write(portalFrame(op, token, body)); err != nil {
			t.Fatal(err)
		}
		status, _ := portalResponse(t, c, op)
		return status
	}
	first := dial("127.0.0.1")
	if status := send(first, portalOpen, cfg.InputToken, nil); status != clipOK {
		t.Fatalf("original peer OPEN: %d", status)
	}
	first.Close()
	// A network recovery may switch between two explicitly allowed overlay peers.
	var second net.Conn
	until := time.Now().Add(3 * time.Second)
	for {
		second = dial("127.0.0.2")
		status := send(second, portalOpen, cfg.InputToken, nil)
		if status == clipOK {
			break
		}
		second.Close()
		if status != clipBusy || time.Now().After(until) {
			t.Fatalf("changed peer OPEN after network drop: %d", status)
		}
		time.Sleep(10 * time.Millisecond)
	}
	defer second.Close()
	// Neither a different IP nor a valid TLS connection bypasses input-token authentication.
	unauthorized := dial("127.0.0.2")
	if status := send(unauthorized, portalOpen, "ffeeddccbbaa99887766554433221100", nil); status != clipAuth {
		t.Fatalf("wrong-token peer was not rejected by authentication: %d", status)
	}
	unauthorized.Close()
	// An unlisted address is rejected before TLS, even with the correct server pin.
	forbidden, err := tls.DialWithDialer(&net.Dialer{Timeout: 4 * time.Second, LocalAddr: &net.TCPAddr{IP: net.ParseIP("127.0.0.3")}}, "tcp", ln.Addr().String(), identity.(*tls.Config))
	if err == nil {
		forbidden.Close()
		t.Fatal("unlisted source address reached input TLS")
	}
	if status := send(second, portalKey, cfg.InputToken, []byte{0, 1, 0, 0}); status != clipOK {
		t.Fatalf("recovered peer KEY: %d", status)
	}
	if keys := x.waitKeys(t, 1); strings.Join(keys, " ") != "a" {
		t.Fatalf("recovered input: %v", keys)
	}
}
