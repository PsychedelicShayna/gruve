package main

import (
	"crypto/rand"
	"crypto/subtle"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"errors"
	"io"
	"net"
	"net/netip"
	"strconv"
	"strings"
	"sync"
	"time"
	"unicode/utf8"
)

const (
	pairLifetime     = 90 * time.Second
	pairAttemptLimit = 5
	pairAckTimeout   = 5 * time.Second
)

// One offer is shared by all advertised interfaces. Credentials never appear
// in the QR or in error messages.
type pairOffer struct {
	name, phoneID string
	cfg           *config
	input         *inputServer
	audioPort     uint16
	code          [64]byte
	expires       time.Time

	mu       sync.Mutex
	failures int
	used     bool
}

type pairReply struct {
	Status     string `json:"status"`
	Port       uint16 `json:"port,omitempty"`
	Token      string `json:"token,omitempty"`
	InputPort  uint16 `json:"input_port,omitempty"`
	InputToken string `json:"input_token,omitempty"`
}

type pairResult uint8

const (
	pairIgnored pairResult = iota
	pairLocked
	pairUnconfirmed
	pairMic
	pairMicInput
	pairStoreFailed
)

func newPairOffer(cfg *config) (*pairOffer, error) {
	if err := cfg.validate(); err != nil {
		return nil, errors.New("invalid pairing configuration")
	}
	if cfg.Token == "" || strings.TrimSpace(cfg.Token) != cfg.Token || !utf8.ValidString(cfg.Token) || strings.ContainsRune(cfg.Token, 0) {
		return nil, errors.New("pairing requires a nonempty UTF-8 token without NUL")
	}
	if cfg.Input && strings.EqualFold(cfg.InputToken, cfg.Token) {
		return nil, errors.New("use distinct audio and input tokens")
	}
	_, port, err := net.SplitHostPort(cfg.Listen)
	n, parseErr := strconv.ParseUint(port, 10, 16)
	if err != nil || parseErr != nil || n == 0 {
		return nil, errors.New("pairing requires a numeric audio port")
	}
	o := &pairOffer{cfg: cfg, audioPort: uint16(n), expires: time.Now().Add(pairLifetime)}
	var secret [32]byte
	rand.Read(secret[:])
	hex.Encode(o.code[:], secret[:])
	clear(secret[:])
	if cfg.Input {
		o.input = newInputServer(newClipServer(cfg, [tokenLen]byte{}, nil))
	}
	return o, nil
}

// The monotonic clock can pause during suspend. End the offer when either
// clock reaches its deadline, even after sleep or a backwards clock change.
func (o *pairOffer) remaining() time.Duration {
	now := time.Now()
	return min(o.expires.Sub(now), o.expires.Round(0).Sub(now))
}

// Claim under the same lock as expiry and the attempt budget. A failed
// delivery must never make the credentials available for a second redemption.
func (o *pairOffer) claim(request *[68]byte) (status string, locked bool) {
	o.mu.Lock()
	defer o.mu.Unlock()
	switch {
	case o.used:
		return "used", false
	case o.remaining() <= 0:
		return "expired", false
	case o.failures >= pairAttemptLimit:
		return "invalid", false
	case string(request[:4]) != "VPP1" || subtle.ConstantTimeCompare(request[4:], o.code[:]) != 1:
		o.failures++
		return "invalid", o.failures == pairAttemptLimit
	default:
		o.used = true
		return "ok", false
	}
}

func (o *pairOffer) inputPort(local netip.Addr) uint16 {
	if o.input != nil {
		for _, addr := range o.cfg.InputListen {
			endpoint, err := netip.ParseAddrPort(addr)
			if err == nil && endpoint.Addr().Unmap() == local.Unmap() {
				return endpoint.Port()
			}
		}
	}
	return 0
}

func (o *pairOffer) handle(c net.Conn) pairResult {
	defer c.Close()
	if !acceptTLS(c) {
		return pairIgnored
	}
	var request [68]byte
	if _, err := io.ReadFull(c, request[:]); err != nil {
		return pairIgnored // A phone may race TLS handshakes on several routes.
	}
	status, locked := o.claim(&request)
	reply := pairReply{Status: status}
	if status == "ok" {
		reply.Port, reply.Token = o.audioPort, o.cfg.Token
		if local, ok := c.LocalAddr().(*net.TCPAddr); ok {
			if port := o.inputPort(local.AddrPort().Addr()); port != 0 && o.input.allowsSource(c.RemoteAddr()) {
				reply.InputPort, reply.InputToken = port, o.cfg.InputToken
			}
		}
	}
	if status == "ok" && o.cfg.PhonesFile != "" {
		var err error
		o.phoneID, reply.Token, reply.InputToken, err = issuePhone(o.cfg, o.name, reply.InputPort != 0)
		if err != nil {
			_ = writePairReply(c, pairReply{Status: "invalid"})
			return pairStoreFailed
		}
	}
	err := writePairReply(c, reply)
	switch {
	case locked:
		return pairLocked
	case status != "ok":
		return pairIgnored
	case err != nil:
		return pairUnconfirmed
	}
	if err := c.SetReadDeadline(time.Now().Add(pairAckTimeout)); err != nil {
		return pairUnconfirmed
	}
	var ack [4]byte
	if _, err := io.ReadFull(c, ack[:]); err != nil || string(ack[:]) != "VPA1" {
		return pairUnconfirmed
	}
	if reply.InputPort != 0 {
		return pairMicInput
	}
	return pairMic
}

func writePairReply(c net.Conn, reply pairReply) error {
	body, err := json.Marshal(reply)
	if err != nil || len(body) > 4096 {
		return errors.New("invalid pairing response")
	}
	var header [8]byte
	copy(header[:], "VPR1")
	binary.BigEndian.PutUint32(header[4:], uint32(len(body)))
	if err := c.SetWriteDeadline(time.Now().Add(2 * time.Second)); err != nil {
		return err
	}
	_, err = c.Write(append(header[:], body...))
	return err
}
