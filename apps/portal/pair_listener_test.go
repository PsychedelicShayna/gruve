package main

import (
	"context"
	"encoding/binary"
	"io"
	"net"
	"net/netip"
	"os"
	"slices"
	"testing"
	"time"
)

func TestPairRoutes(t *testing.T) {
	cfg := defaultConfig()
	cfg.Input = true
	cfg.InputToken = fixtureInputToken
	cfg.InputListen = []string{"[2001:db8::1]:49001"}
	cfg.InputAllow = []string{"192.0.2.2"}
	o := testPairOffer(t, cfg)
	v4 := netip.MustParseAddr("192.0.2.1")
	v6 := netip.MustParseAddr("2001:db8::1")
	discovered := []netip.Addr{netip.MustParseAddr("127.0.0.1"), v4, v6, v4, netip.MustParseAddr("fe80::1")}
	hosts, err := o.hosts("", discovered)
	if err != nil || !slices.Equal(hosts, []netip.Addr{v6, v4}) {
		t.Fatal("input route not preferred or unsafe address included")
	}
	for _, invalid := range []string{"::", "0.0.0.0", "host.example", "fe80::1", "2001:db8::1%zone", "192.0.2.1,"} {
		if _, err := o.hosts(invalid, nil); err == nil {
			t.Fatal("invalid route accepted")
		}
	}
	for _, listen := range []string{"0.0.0.0:49000", "[::]:49000"} {
		o.cfg.Listen = listen
		for _, explicit := range []string{"", "192.0.2.1,2001:db8::1"} {
			hosts, err := o.hosts(explicit, discovered)
			if err != nil || !slices.Equal(hosts, []netip.Addr{v6, v4}) {
				t.Fatal("wildcard excluded a usable address family")
			}
		}
	}
	for _, route := range []struct{ bind, other netip.Addr }{{v4, v6}, {v6, v4}} {
		o.cfg.Listen = netip.AddrPortFrom(route.bind, 49000).String()
		if _, err := o.hosts(route.other.String(), nil); err == nil {
			t.Fatal("address outside listener")
		}
		if hosts, err := o.hosts("", discovered); err != nil || !slices.Equal(hosts, []netip.Addr{route.bind}) {
			t.Fatal("wrong selected address")
		}
	}
}

func TestPairListenerStopsOnReceiptAndClosesIdlePeers(t *testing.T) {
	o := testPairOffer(t, defaultConfig())
	ln, err := testTLSListen(t)
	if err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithTimeout(t.Context(), 5*time.Second)
	defer cancel()
	done := make(chan pairResult, 1)
	go func() { r, _ := o.serve(ctx, pairListeners{ln}); done <- r }()
	idle, err := net.DialTimeout("tcp", ln.Addr().String(), time.Second)
	if err != nil {
		t.Fatal(err)
	}
	defer idle.Close()
	c, err := testTLSDial(t, ln.Addr().String())
	if err != nil {
		t.Fatal(err)
	}
	defer c.Close()
	c.SetDeadline(time.Now().Add(2 * time.Second))
	request := pairRequest(o)
	if _, err := c.Write(request[:]); err != nil {
		t.Fatal(err)
	}
	var header [8]byte
	if _, err := io.ReadFull(c, header[:]); err != nil {
		t.Fatal(err)
	}
	if _, err := io.CopyN(io.Discard, c, int64(binary.BigEndian.Uint32(header[4:]))); err != nil {
		t.Fatal(err)
	}
	if _, err := c.Write([]byte("VPA1")); err != nil {
		t.Fatal(err)
	}
	select {
	case result := <-done:
		if result != pairMic {
			t.Fatal("unconfirmed")
		}
	case <-time.After(time.Second):
		t.Fatal("did not stop after receipt")
	}
	idle.SetReadDeadline(time.Now().Add(time.Second))
	if _, err := idle.Read(make([]byte, 1)); err == nil || os.IsTimeout(err) {
		t.Fatal("idle TLS handshake still open")
	}
}

func TestPairListenerExpiresUnused(t *testing.T) {
	o := testPairOffer(t, defaultConfig())
	ln, err := testTLSListen(t)
	if err != nil {
		t.Fatal(err)
	}
	o.expires = time.Now().Add(10 * time.Millisecond)
	ctx, cancel := context.WithTimeout(t.Context(), time.Second)
	defer cancel()
	if _, err := o.serve(ctx, pairListeners{ln}); err == nil || ctx.Err() != nil {
		t.Fatal("did not expire")
	}
	if c, err := net.DialTimeout("tcp", ln.Addr().String(), time.Second); err == nil {
		c.Close()
		t.Fatal("listener still open")
	}
}

func TestPairCancelAfterDeliveryIsUnconfirmed(t *testing.T) {
	o := testPairOffer(t, defaultConfig())
	ln, err := testTLSListen(t)
	if err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithCancel(t.Context())
	defer cancel()
	done := make(chan pairResult, 1)
	go func() { result, _ := o.serve(ctx, pairListeners{ln}); done <- result }()
	c, err := testTLSDial(t, ln.Addr().String())
	if err != nil {
		t.Fatal(err)
	}
	defer c.Close()
	c.SetDeadline(time.Now().Add(2 * time.Second))
	request := pairRequest(o)
	if _, err := c.Write(request[:]); err != nil {
		t.Fatal(err)
	}
	var header [8]byte
	if _, err := io.ReadFull(c, header[:]); err != nil {
		t.Fatal(err)
	}
	if _, err := io.CopyN(io.Discard, c, int64(binary.BigEndian.Uint32(header[4:]))); err != nil {
		t.Fatal(err)
	}
	cancel()
	select {
	case result := <-done:
		if result != pairUnconfirmed {
			t.Fatal("lost delivery outcome on cancellation")
		}
	case <-time.After(time.Second):
		t.Fatal("did not interrupt receipt wait")
	}
}
