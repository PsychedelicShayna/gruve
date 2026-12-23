package main

import (
	"bytes"
	"crypto/aes"
	"crypto/cipher"
	"encoding/binary"
	"encoding/hex"
	"errors"
	"net"
	"net/netip"
	"os"
	"strings"
	"testing"
	"time"
)

func testSeal(t testing.TB, g audioGrant, seq uint32, pcm []byte) []byte {
	t.Helper()
	key, _ := hex.DecodeString(g.Key)
	prefix, _ := hex.DecodeString(g.Prefix)
	id, _ := hex.DecodeString(g.ID)
	block, err := aes.NewCipher(key)
	if err != nil {
		t.Fatal(err)
	}
	aead, err := cipher.NewGCM(block)
	if err != nil {
		t.Fatal(err)
	}
	var nonce [12]byte
	copy(nonce[:8], prefix)
	binary.BigEndian.PutUint32(nonce[8:], seq)
	buf := make([]byte, audioHeaderLen, len(pcm)+audioHeaderLen+16)
	copy(buf, "VPRT")
	buf[4], buf[5] = 2, g.Channels
	binary.BigEndian.PutUint32(buf[8:], g.Rate)
	binary.BigEndian.PutUint32(buf[12:], seq)
	copy(buf[16:], id)
	return aead.Seal(buf, nonce[:], pcm, buf)
}

func TestEncryptedAudioTamperReplayPeerExpiryAndRotation(t *testing.T) {
	cfg := defaultConfig()
	now := time.Now()
	addr := &net.UDPAddr{IP: net.IPv4(127, 0, 0, 1), Port: 5000}
	var sessions audioSessions
	grant, err := sessions.grant(remoteIP(addr), &cfg, now)
	if err != nil {
		t.Fatal(err)
	}
	pcm := []byte{0, 0, 1, 0, 255, 127, 0, 128}
	original := testSeal(t, grant, 10, pcm)
	for _, offset := range []int{0, 4, 5, 6, 8, 12, 16, 32, len(original) - 1} {
		bad := bytes.Clone(original)
		bad[offset] ^= 1
		if _, err := sessions.open(bad, addr, 48000, 1, now); err == nil {
			t.Fatalf("accepted tampering at %d", offset)
		}
	}
	wrongPeer := &net.UDPAddr{IP: net.IPv4(127, 0, 0, 2), Port: 5000}
	if _, err := sessions.open(bytes.Clone(original), wrongPeer, 48000, 1, now); err == nil {
		t.Fatal("accepted another peer")
	}
	f, err := sessions.open(bytes.Clone(original), addr, 48000, 1, now)
	if err != nil || !bytes.Equal(f.payload, pcm) || f.seq != 10 {
		t.Fatalf("valid audio: %v", err)
	}
	if _, err := sessions.open(bytes.Clone(original), addr, 48000, 1, now); !errors.Is(err, errAudioReplay) {
		t.Fatalf("replay: %v", err)
	}
	// A not-yet-seen reordered packet is authenticated once within the 64-slot window.
	if _, err := sessions.open(testSeal(t, grant, 9, pcm), addr, 48000, 1, now); err != nil {
		t.Fatal(err)
	}
	if _, err := sessions.open(testSeal(t, grant, 9, pcm), addr, 48000, 1, now); !errors.Is(err, errAudioReplay) {
		t.Fatal("reordered replay accepted")
	}
	if _, err := sessions.open(testSeal(t, grant, 100, pcm), addr, 48000, 1, now); err != nil {
		t.Fatal(err)
	}
	if _, err := sessions.open(testSeal(t, grant, 11, pcm), addr, 48000, 1, now); !errors.Is(err, errAudioReplay) {
		t.Fatal("old-window packet accepted")
	}
	next, err := sessions.grant(remoteIP(addr), &cfg, now)
	if err != nil {
		t.Fatal(err)
	}
	if next.ID == grant.ID || next.Key == grant.Key || next.Prefix == grant.Prefix {
		t.Fatal("reused session material")
	}
	if _, err := sessions.open(testSeal(t, grant, 101, pcm), addr, 48000, 1, now); err != nil {
		t.Fatal("old key retired before switch")
	}
	if _, err := sessions.open(testSeal(t, next, 0, pcm), addr, 48000, 1, now); err != nil {
		t.Fatal(err)
	}
	if _, err := sessions.open(testSeal(t, grant, 102, pcm), addr, 48000, 1, now); err == nil {
		t.Fatal("superseded key accepted")
	}
	if _, err := sessions.open(testSeal(t, next, 1, pcm), addr, 48000, 1, now.Add(audioLifetime)); err == nil {
		t.Fatal("expired key accepted")
	}
	legacy := make([]byte, 1968)
	copy(legacy, "VPRT")
	legacy[4] = 1
	if _, err := sessions.open(legacy, addr, 48000, 1, now); !errors.Is(err, errBadVersion) {
		t.Fatal("plaintext audio accepted")
	}
}

func TestAudioSessionCapacityAndPendingReplacement(t *testing.T) {
	var s audioSessions
	cfg := defaultConfig()
	now := time.Now()
	for i := 1; i <= 8; i++ {
		if _, err := s.grant(netip.AddrFrom4([4]byte{127, 0, 0, byte(i)}), &cfg, now); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := s.grant(netip.MustParseAddr("127.0.0.9"), &cfg, now); err == nil {
		t.Fatal("unbounded sessions")
	}
	for i := 0; i < 20; i++ {
		if _, err := s.grant(netip.MustParseAddr("127.0.0.1"), &cfg, now); err != nil {
			t.Fatal("pending replacement exhausted capacity")
		}
	}
	if _, err := s.grant(netip.MustParseAddr("127.0.0.9"), &cfg, now.Add(audioLifetime)); err != nil {
		t.Fatal("expired capacity not reclaimed")
	}
}

func TestEncryptedAudioVectors(t *testing.T) {
	data, err := os.ReadFile("../testdata/audio-vectors.txt")
	if err != nil {
		t.Fatal(err)
	}
	for _, line := range strings.Split(string(data), "\n") {
		if line == "" || strings.HasPrefix(line, "#") {
			continue
		}
		f := strings.Split(line, "|")
		if len(f) != 6 {
			t.Fatal("vector fields")
		}
		seqBytes, _ := hex.DecodeString(f[3])
		pcm, _ := hex.DecodeString(f[4])
		expected, _ := hex.DecodeString(f[5])
		g := audioGrant{ID: f[0], Key: f[1], Prefix: f[2], Rate: 48000, Channels: 1}
		if !bytes.Equal(testSeal(t, g, binary.BigEndian.Uint32(seqBytes), pcm), expected) {
			t.Fatal("cross-language AEAD vector mismatch")
		}
	}
}

func TestEncryptedAudioReceiveAllocations(t *testing.T) {
	var s audioSessions
	cfg := defaultConfig()
	now := time.Now()
	addr := &net.UDPAddr{IP: net.IPv4(127, 0, 0, 1), Port: 5000}
	g, err := s.grant(remoteIP(addr), &cfg, now)
	if err != nil {
		t.Fatal(err)
	}
	key, _ := hex.DecodeString(g.Key)
	block, _ := aes.NewCipher(key)
	aead, _ := cipher.NewGCM(block)
	prefix, _ := hex.DecodeString(g.Prefix)
	var nonce [12]byte
	copy(nonce[:8], prefix)
	pcm := make([]byte, 1920)
	buf := testSeal(t, g, 0, pcm)
	var seq uint32
	allocs := testing.AllocsPerRun(1000, func() {
		seq++
		binary.BigEndian.PutUint32(buf[12:], seq)
		binary.BigEndian.PutUint32(nonce[8:], seq)
		aead.Seal(buf[:audioHeaderLen], nonce[:], pcm, buf[:audioHeaderLen])
		if _, err := s.open(buf, addr, 48000, 1, now); err != nil {
			panic(err)
		}
	})
	if allocs != 0 {
		t.Fatalf("encrypted packet receive allocated %.2f times", allocs)
	}
}
