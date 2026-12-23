package main

import (
	"bytes"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"io"
	"net"
	"strings"
	"sync"
	"testing"
	"time"
)

func testPairOffer(t *testing.T, cfg config) *pairOffer {
	t.Helper()
	cfg.Token = "synthetic-é"
	o, err := newPairOffer(&cfg)
	if err != nil {
		t.Fatal(err)
	}
	return o
}

func pairRequest(o *pairOffer) [68]byte {
	var request [68]byte
	copy(request[:], "VPP1")
	copy(request[4:], o.code[:])
	return request
}

func TestPairSingleRedemption(t *testing.T) {
	o := testPairOffer(t, defaultConfig())
	request := pairRequest(o)
	if _, err := hex.DecodeString(string(o.code[:])); err != nil || o.code == testPairOffer(t, defaultConfig()).code {
		t.Fatal("invalid or repeated code")
	}
	var wg sync.WaitGroup
	results := make(chan string, 32)
	start := make(chan struct{})
	for range cap(results) {
		wg.Go(func() {
			<-start
			status, _ := o.claim(&request)
			results <- status
		})
	}
	close(start)
	wg.Wait()
	close(results)
	counts := map[string]int{}
	for status := range results {
		counts[status]++
	}
	if counts["ok"] != 1 || counts["used"] != 31 {
		t.Fatal("code was not single-use")
	}
}

func TestPairIncompleteRequestSpendsNoAttempt(t *testing.T) {
	o := testPairOffer(t, defaultConfig())
	ln, err := testTLSListen(t)
	if err != nil {
		t.Fatal(err)
	}
	defer ln.Close()
	done := make(chan pairResult, 1)
	go func() {
		c, err := ln.Accept()
		if err != nil {
			close(done)
			return
		}
		done <- o.handle(c)
	}()
	c, err := testTLSDial(t, ln.Addr().String())
	if err != nil {
		t.Fatal(err)
	}
	request := pairRequest(o)
	c.SetDeadline(time.Now().Add(time.Second))
	_, err = c.Write(request[:67])
	c.Close()
	if err != nil {
		t.Fatal(err)
	}
	select {
	case result, ok := <-done:
		if !ok || result != pairIgnored || o.failures != 0 || o.used {
			t.Fatal("partial request spent an attempt")
		}
	case <-time.After(time.Second):
		t.Fatal("handler did not release the probe")
	}
	if reply, result := roundTripPair(t, o, request, "VPA1"); reply.Status != "ok" || result != pairMic {
		t.Fatal("redemption after incomplete probe failed")
	}
}

// Drive the actual exchange through the same pinned TLS fixture as VPCT.
func roundTripPair(t *testing.T, o *pairOffer, request [68]byte, ack string) (pairReply, pairResult) {
	t.Helper()
	ln, err := testTLSListen(t)
	if err != nil {
		t.Fatal(err)
	}
	defer ln.Close()
	done := make(chan pairResult, 1)
	go func() {
		c, err := ln.Accept()
		if err != nil {
			done <- pairIgnored
			return
		}
		done <- o.handle(c)
	}()
	client, err := testTLSDial(t, ln.Addr().String())
	if err != nil {
		t.Fatal(err)
	}
	defer client.Close()
	client.SetDeadline(time.Now().Add(3 * time.Second))
	for _, chunk := range [][]byte{request[:5], request[5:]} {
		if _, err := client.Write(chunk); err != nil {
			t.Fatal(err)
		}
	}
	var header [8]byte
	if _, err := io.ReadFull(client, header[:]); err != nil || string(header[:4]) != "VPR1" {
		t.Fatal("bad response header")
	}
	n := binary.BigEndian.Uint32(header[4:])
	if n > 4096 {
		t.Fatal("excessive reply")
	}
	body := make([]byte, n)
	if _, err := io.ReadFull(client, body); err != nil {
		t.Fatal(err)
	}
	var reply pairReply
	if json.Unmarshal(body, &reply) != nil {
		t.Fatal("bad response JSON")
	}
	if reply.Status != "ok" && string(body) != `{"status":"`+reply.Status+`"}` {
		t.Fatal("extra fields in rejection")
	}
	if reply.InputPort == 0 && bytes.Contains(body, []byte("input_")) {
		t.Fatal("partial input credentials")
	}
	if ack != "" {
		if _, err := client.Write([]byte(ack)); err != nil {
			t.Fatal(err)
		}
	}
	client.Close()
	select {
	case r := <-done:
		return reply, r
	case <-time.After(2 * time.Second):
		t.Fatal("pairing did not stop")
	}
	return pairReply{}, pairIgnored
}

func TestPairInputPolicy(t *testing.T) {
	for _, tc := range []struct {
		name, listen, peer string
		input              bool
	}{
		{"same route", "127.0.0.1:49501", "127.0.0.1", true},
		{"different route", "192.0.2.1:49501", "127.0.0.1", false},
		{"unlisted phone", "127.0.0.1:49501", "192.0.2.1", false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			cfg := defaultConfig()
			cfg.Listen = ":49500"
			cfg.Input = true
			cfg.InputToken = fixtureInputToken
			cfg.InputListen = []string{tc.listen}
			cfg.InputAllow = []string{tc.peer}
			o := testPairOffer(t, cfg)
			reply, result := roundTripPair(t, o, pairRequest(o), "VPA1")
			if reply.Status != "ok" || reply.Port != 49500 || reply.Token != o.cfg.Token {
				t.Fatal("wrong audio settings")
			}
			if tc.input {
				if reply.InputPort != 49501 || reply.InputToken != cfg.InputToken || result != pairMicInput {
					t.Fatal("missing input settings")
				}
			} else if reply.InputToken != "" || reply.InputPort != 0 || result != pairMic {
				t.Fatal("unexpected input settings")
			}
		})
	}
}

func TestPairRejectionAndMissingReceipt(t *testing.T) {
	o := testPairOffer(t, defaultConfig())
	wrong := pairRequest(o)
	wrong[67] ^= 1
	for i := 1; i <= pairAttemptLimit; i++ {
		reply, result := roundTripPair(t, o, wrong, "")
		if reply.Status != "invalid" || (result == pairLocked) != (i == pairAttemptLimit) {
			t.Fatal("wrong attempt limit")
		}
	}
	if reply, _ := roundTripPair(t, o, pairRequest(o), ""); reply.Status != "invalid" {
		t.Fatal("accepted after lockout")
	}
	o = testPairOffer(t, defaultConfig())
	o.expires = time.Now()
	if reply, _ := roundTripPair(t, o, pairRequest(o), ""); reply.Status != "expired" {
		t.Fatal("accepted expired code")
	}
	for _, ack := range []string{"", "VPA2"} {
		o = testPairOffer(t, defaultConfig())
		if reply, result := roundTripPair(t, o, pairRequest(o), ack); reply.Status != "ok" || result != pairUnconfirmed {
			t.Fatal("missing receipt reported success")
		}
		if reply, _ := roundTripPair(t, o, pairRequest(o), ""); reply.Status != "used" {
			t.Fatal("code reusable without receipt")
		}
	}
}

func TestPairRejectsCleartextAndInvalidConfig(t *testing.T) {
	o := testPairOffer(t, defaultConfig())
	left, right := net.Pipe()
	defer right.Close()
	if o.handle(left) != pairIgnored || o.used || o.failures != 0 {
		t.Fatal("accepted plaintext")
	}
	for _, token := range []string{"", "a\x00b", "\xff", strings.Repeat("é", 17)} {
		cfg := defaultConfig()
		cfg.Token = token
		if _, err := newPairOffer(&cfg); err == nil {
			t.Fatal("invalid token")
		}
	}
}

func TestPairRefusesAmbiguousCredentials(t *testing.T) {
	cfg := defaultConfig()
	for _, token := range []string{"   ", " token", "token\t"} {
		cfg.Token = token
		if _, err := newPairOffer(&cfg); err == nil {
			t.Fatal("token changes after Android trim")
		}
	}
	cfg.Input = true
	cfg.Token = strings.ToUpper(fixtureInputToken)
	cfg.InputToken = fixtureInputToken
	cfg.InputListen = []string{"192.0.2.1:49001"}
	cfg.InputAllow = []string{"192.0.2.2"}
	if _, err := newPairOffer(&cfg); err == nil {
		t.Fatal("reused input token")
	}
}

func TestPairManagedPhone(t *testing.T) {
	cfg := testPhoneConfig(t)
	cfg.Input = true
	cfg.InputToken = fixtureInputToken
	cfg.InputListen = []string{"127.0.0.1:49501"}
	cfg.InputAllow = []string{"127.0.0.1"}
	for _, input := range []bool{true, false} {
		if !input {
			cfg.InputAllow = []string{"192.0.2.1"}
		}
		o := testPairOffer(t, cfg)
		o.name = "Blue"
		reply, result := roundTripPair(t, o, pairRequest(o), "VPA1")
		if reply.Status != "ok" || reply.Token == o.cfg.Token || !strings.HasPrefix(reply.Token, "vp1_") || o.phoneID != phoneHash("id", reply.Token)[:16] {
			t.Fatal("pairing did not issue an individual credential")
		}
		b, err := readPhones(cfg.PhonesFile)
		if err != nil || len(b.Phones) == 0 {
			t.Fatal("no registered phone")
		}
		p := b.Phones[len(b.Phones)-1]
		if p.ID != o.phoneID || p.Name != o.name || p.Audio != phoneHash("audio", reply.Token) {
			t.Fatal("wrong record")
		}
		if input {
			if result != pairMicInput || reply.InputToken == cfg.InputToken || p.Input != phoneHash("input", reply.InputToken) {
				t.Fatal("missing individual input grant")
			}
		} else if result != pairMic || reply.InputToken != "" || p.Input != "" {
			t.Fatal("issued input outside allow-list")
		}
	}
	o := testPairOffer(t, cfg)
	o.cfg.PhonesFile += ".missing"
	reply, result := roundTripPair(t, o, pairRequest(o), "")
	if reply.Status != "invalid" || result != pairStoreFailed || o.phoneID != "" {
		t.Fatal("registry failure fell back to shared credentials")
	}
}
