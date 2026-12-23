package main

import (
	"bytes"
	"crypto/subtle"
	"encoding/binary"
	"encoding/json"
	"io"
	"unicode/utf8"
)

const (
	portalHealth      byte = 1
	portalAudio       byte = 2
	portalOpen        byte = 16
	portalMove        byte = 17
	portalButton      byte = 18
	portalKey         byte = 19
	portalHeartbeat   byte = 20
	portalClose       byte = 21
	portalText        byte = 22
	portalAction      byte = 23
	portalUnsupported byte = 6
	portalNotOpen     byte = 8
)

const maxInputText = maxClipboardLen
const maxInputActionName = 64

func validInputActionName(name string) bool {
	if len(name) == 0 || len(name) > maxInputActionName {
		return false
	}
	for _, c := range name {
		if !(c >= 'a' && c <= 'z' || c >= 'A' && c <= 'Z' || c >= '0' && c <= '9' || c == '_' || c == '-') {
			return false
		}
	}
	return true
}

type portalRequest struct {
	op   byte
	data [8]byte
	body []byte // allocated only for variable-length TEXT/ACTION
}

// Read the fixed header and authenticate before reading any operation body.
func readPortal(r io.Reader, token [32]byte) (portalRequest, byte) {
	return readPortalAuth(r, func(got [tokenLen]byte) bool {
		return subtle.ConstantTimeCompare(got[:], token[:]) == 1
	})
}

func readPortalAuth(r io.Reader, check func([tokenLen]byte) bool) (portalRequest, byte) {
	var h [44]byte
	var q portalRequest
	if _, err := io.ReadFull(r, h[:]); err != nil {
		return q, clipMalformed
	}
	q.op = h[5]
	if string(h[:4]) != "VPCT" || h[6] != 0 || h[7] != 0 {
		return q, clipMalformed
	}
	if h[4] != 1 {
		return q, portalUnsupported
	}
	if !check([tokenLen]byte(h[12:44])) {
		return q, clipAuth
	}
	n := binary.BigEndian.Uint32(h[8:12])
	var want uint32
	switch q.op {
	case portalText, portalAction:
		limit := uint32(maxInputText)
		if q.op == portalAction {
			limit = maxInputActionName
		}
		if n > limit {
			return q, clipTooLarge
		}
		q.body = make([]byte, int(n))
		if _, err := io.ReadFull(r, q.body); err != nil {
			return q, clipMalformed
		}
		if !utf8.Valid(q.body) || bytes.IndexByte(q.body, 0) >= 0 || (q.op == portalAction && !validInputActionName(string(q.body))) {
			return q, clipMalformed
		}
		return q, clipOK
	case portalHealth:
		want = 8
	case portalMove, portalKey:
		want = 4
	case portalButton:
		want = 2
	case portalAudio, portalOpen, portalHeartbeat, portalClose:
		want = 0
	default:
		return q, portalUnsupported
	}
	if n > 8 {
		return q, clipTooLarge
	}
	if n != want {
		return q, clipMalformed
	}
	if _, err := io.ReadFull(r, q.data[:n]); err != nil {
		return q, clipMalformed
	}
	if q.op == portalHealth && (q.data[2]&^byte(3) != 0 || q.data[3] != 0 || (q.data[2]&1 != 0 && binary.BigEndian.Uint16(q.data[:2]) == 0)) {
		return q, clipMalformed
	}
	return q, clipOK
}

func replyPortal(w io.Writer, op, status byte, body any) error {
	if body == nil {
		body = struct{}{}
	}
	b, err := json.Marshal(body)
	if err != nil {
		return err
	}
	if len(b) > 16384 {
		b = []byte(`{"message":"response too large"}`)
		status = clipTooLarge
	}
	var h [12]byte
	copy(h[:4], "VPCR")
	h[4], h[5], h[6] = 1, op, status
	binary.BigEndian.PutUint32(h[8:12], uint32(len(b)))
	if _, err := w.Write(h[:]); err != nil {
		return err
	}
	_, err = w.Write(b)
	return err
}

func portalError(w io.Writer, op, status byte, message string) {
	if len(message) > 512 {
		message = message[:512]
	}
	_ = replyPortal(w, op, status, map[string]string{"message": message})
}
