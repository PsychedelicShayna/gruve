package main

import "errors"

// VPRT v2 is an AES-256-GCM datagram. The 32-byte authenticated header is:
// magic[4], version=2, channels, reserved u16=0, rate u32, sequence u32,
// session ID[16]. Ciphertext PCM and a 16-byte GCM tag follow. All integers
// are big-endian; plaintext PCM is signed 16-bit little-endian.
// Session key + random 8-byte nonce prefix are obtained only over pinned TLS.
// Nonce = prefix || sequence; a session never wraps its sequence counter.
const (
	tokenLen       = 32
	maxDatagramLen = 2048
)

var (
	errBadVersion = errors.New("encrypted VPRT v2 required")
	errBadFormat  = errors.New("encrypted audio format/length mismatch")
)

type frame struct {
	owner   *phonePermit
	seq     uint32
	payload []byte
	session [16]byte
}

// Tokens exist only inside TLS-protected control/clipboard frames.
func tokenField(s string) ([tokenLen]byte, bool) {
	var t [tokenLen]byte
	if len(s) > tokenLen {
		return t, false
	}
	copy(t[:], s)
	return t, true
}
