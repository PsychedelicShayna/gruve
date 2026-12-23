package main

import (
	"crypto/aes"
	"crypto/cipher"
	"crypto/rand"
	"encoding/binary"
	"encoding/hex"
	"errors"
	"net"
	"net/netip"
	"sync"
	"time"
)

const audioLifetime = 10 * time.Minute
const audioHeaderLen = 32
const audioMaxPCM = 1920

var errAudioAuth = errors.New("encrypted audio authentication/session rejected")
var errAudioReplay = errors.New("encrypted audio replay/late window rejected")

type audioSession struct {
	owner      *phonePermit
	id         [16]byte
	nonce      [12]byte // random eight-byte prefix followed by the packet's u32 sequence
	aead       cipher.AEAD
	peer       netip.Addr
	expires    time.Time
	generation uint64
	highest    uint32
	window     uint64
	seen       bool
	active     bool
}
type audioSessions struct {
	mu         sync.Mutex
	slots      [8]audioSession
	generation uint64
}
type audioGrant struct {
	ID       string `json:"session_id"`
	Key      string `json:"key"`
	Prefix   string `json:"nonce_prefix"`
	Lifetime int64  `json:"expires_in_ms"`
	Rate     uint32 `json:"rate"`
	Channels uint8  `json:"channels"`
	MaxPCM   int    `json:"max_pcm"`
}

func remoteIP(addr net.Addr) netip.Addr {
	switch a := addr.(type) {
	case *net.TCPAddr:
		ip, _ := netip.AddrFromSlice(a.IP)
		return ip.Unmap()
	case *net.UDPAddr:
		ip, _ := netip.AddrFromSlice(a.IP)
		return ip.Unmap()
	}
	host, _, _ := net.SplitHostPort(addr.String())
	ip, _ := netip.ParseAddr(host)
	return ip.Unmap()
}

// At most one active and one pending key per phone and IP. A new key retires the previous
// active key only on its first authenticated datagram, avoiding a renewal gap.
func (s *audioSessions) grant(peer netip.Addr, cfg *config, now time.Time) (audioGrant, error) {
	return s.grantFor(nil, peer, cfg, now)
}

func (s *audioSessions) purgeRevoked() {
	s.mu.Lock()
	defer s.mu.Unlock()
	for i := range s.slots {
		if !s.slots[i].owner.valid() {
			s.slots[i] = audioSession{}
		}
	}
}

func (s *audioSessions) grantFor(owner *phonePermit, peer netip.Addr, cfg *config, now time.Time) (audioGrant, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if !owner.valid() {
		return audioGrant{}, errAudioAuth
	}
	slot := -1
	for i := range s.slots {
		p := &s.slots[i]
		if p.aead != nil && !now.Before(p.expires) {
			*p = audioSession{}
		}
		if p.aead == nil && slot < 0 {
			slot = i
		}
		if p.aead != nil && p.peer == peer && p.owner == owner && !p.active {
			slot = i
			break
		}
	}
	if slot < 0 {
		return audioGrant{}, errors.New("audio session capacity reached")
	}
	var key [32]byte
	next := audioSession{owner: owner}
	if _, err := rand.Read(key[:]); err != nil {
		return audioGrant{}, err
	}
	if _, err := rand.Read(next.id[:]); err != nil {
		return audioGrant{}, err
	}
	if _, err := rand.Read(next.nonce[:8]); err != nil {
		return audioGrant{}, err
	}
	block, err := aes.NewCipher(key[:])
	if err != nil {
		return audioGrant{}, err
	}
	next.aead, err = cipher.NewGCM(block)
	if err != nil {
		return audioGrant{}, err
	}
	s.generation++
	next.peer, next.expires, next.generation = peer, now.Add(audioLifetime), s.generation
	s.slots[slot] = next
	grant := audioGrant{hex.EncodeToString(next.id[:]), hex.EncodeToString(key[:]), hex.EncodeToString(next.nonce[:8]), audioLifetime.Milliseconds(), cfg.Rate, cfg.Channels, audioMaxPCM}
	clear(key[:])
	return grant, nil
}

// open decrypts in place. The receive loop owns buf; no per-packet PCM copy,
// cipher construction, nonce allocation or unbounded session map is needed.
func (s *audioSessions) open(buf []byte, addr net.Addr, rate uint32, channels uint8, now time.Time) (frame, error) {
	if len(buf) < audioHeaderLen+16+2*int(channels) || len(buf) > audioHeaderLen+audioMaxPCM+16 {
		return frame{}, errBadFormat
	}
	if string(buf[:4]) != "VPRT" || buf[4] != 2 {
		return frame{}, errBadVersion
	}
	if buf[5] != channels || buf[6] != 0 || buf[7] != 0 || binary.BigEndian.Uint32(buf[8:12]) != rate {
		return frame{}, errBadFormat
	}
	if (len(buf)-audioHeaderLen-16)%(2*int(channels)) != 0 {
		return frame{}, errBadFormat
	}
	id := [16]byte(buf[16:32])
	seq := binary.BigEndian.Uint32(buf[12:16])
	peer := remoteIP(addr)
	s.mu.Lock()
	defer s.mu.Unlock()
	for i := range s.slots {
		p := &s.slots[i]
		if p.aead == nil || p.id != id || p.peer != peer {
			continue
		}
		if !p.owner.valid() || !now.Before(p.expires) {
			*p = audioSession{}
			return frame{}, errAudioAuth
		}
		// Sequences are ordinary monotonic u32, never modulo/wrapping within a key.
		if p.seen && seq <= p.highest {
			delta := p.highest - seq
			if delta >= 64 || p.window&(uint64(1)<<delta) != 0 {
				return frame{}, errAudioReplay
			}
		}
		binary.BigEndian.PutUint32(p.nonce[8:], seq)
		pcm, err := p.aead.Open(buf[audioHeaderLen:audioHeaderLen], p.nonce[:], buf[audioHeaderLen:], buf[:audioHeaderLen])
		if err != nil {
			return frame{}, errAudioAuth
		}
		if !p.seen {
			p.highest, p.window, p.seen = seq, 1, true
		} else if seq > p.highest {
			shift := seq - p.highest
			if shift >= 64 {
				p.window = 1
			} else {
				p.window = p.window<<shift | 1
			}
			p.highest = seq
		} else {
			p.window |= uint64(1) << (p.highest - seq)
		}
		if !p.active {
			p.active = true
			for j := range s.slots {
				old := &s.slots[j]
				if j != i && old.peer == peer && old.owner == p.owner && old.generation < p.generation {
					*old = audioSession{}
				}
			}
		}
		return frame{seq: seq, payload: pcm, session: id, owner: p.owner}, nil
	}
	return frame{}, errAudioAuth
}

func (s *audioSessions) maintain() func() {
	done := make(chan struct{})
	go func() {
		ticker := time.NewTicker(time.Minute)
		defer ticker.Stop()
		for {
			select {
			case now := <-ticker.C:
				s.mu.Lock()
				for i := range s.slots {
					if !now.Before(s.slots[i].expires) {
						s.slots[i] = audioSession{}
					}
				}
				s.mu.Unlock()
			case <-done:
				s.mu.Lock()
				clear(s.slots[:])
				s.mu.Unlock()
				return
			}
		}
	}()
	return func() { close(done) }
}
