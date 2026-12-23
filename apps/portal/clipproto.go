package main

import (
	"crypto/subtle"
	"encoding/binary"
	"errors"
	"fmt"
	"io"
	"strings"
	"unicode/utf8"
)

// Clipboard control messages are carried only inside authenticated TLS on the
// same port number as encrypted UDP audio. One request per TLS connection.
// All integers are big-endian.
//
//	request:
//	offset size  field
//	0      4     magic "VPCL"
//	4      1     version (1)
//	5      1     op (1 = set clipboard text)
//	6      1     paste method, see pasteMethod (0 = the daemon's paste_method)
//	7      1     reserved (0)
//	8      4     payload length n in bytes, at most maxClipboardLen
//	12     32    token, zero-padded (compared constant-time)
//	44     n     payload: UTF-8 text, no NUL bytes
//
//	response: one status byte, see the clip* constants.
//
// The inner VPCL framing is unchanged. Plain TCP and VPRT v1 are rejected:
// upgrading from 0.4 or earlier requires a coordinated daemon/app cutover.
const (
	clipVersion     = 1
	clipHeaderLen   = 44
	clipOpSetText   = 1
	maxClipboardLen = 1 << 20
)

var clipMagic = [4]byte{'V', 'P', 'C', 'L'}

// Response status bytes.
const (
	clipOK          = 0 // clipboard set and paste performed (or paste method is none)
	clipMalformed   = 1 // bad magic, version, op, method, reserved field, length or text
	clipAuth        = 2 // token mismatch
	clipDisabled    = 3 // feature off in the daemon's config
	clipTooLarge    = 4 // payload longer than maxClipboardLen
	clipSetFailed   = 5 // no usable clipboard tool or it failed; nothing was pasted
	clipPasteFailed = 6 // clipboard was set but the paste action failed
	clipBusy        = 7 // too many concurrent control connections
)

func clipStatusText(s byte) string {
	switch s {
	case clipOK:
		return "ok"
	case clipMalformed:
		return "malformed request"
	case clipAuth:
		return "token rejected"
	case clipDisabled:
		return "clipboard disabled on the PC"
	case clipTooLarge:
		return "text too large"
	case clipSetFailed:
		return "PC could not set the clipboard"
	case clipPasteFailed:
		return "clipboard set, paste failed"
	case clipBusy:
		return "PC busy"
	}
	return fmt.Sprintf("unknown status %d", s)
}

type pasteMethod uint8

const (
	pasteDefault    pasteMethod = 0
	pasteCtrlV      pasteMethod = 1
	pasteCtrlShiftV pasteMethod = 2
	pasteCtrlInsert pasteMethod = 3
	pastePlainP     pasteMethod = 4
	pasteType       pasteMethod = 5 // type the text key by key instead of pasting
	pasteNone       pasteMethod = 6 // set the clipboard only
	pasteMethodMax              = pasteNone
)

var pasteNames = [...]string{"default", "ctrl+v", "ctrl+shift+v", "ctrl+insert", "p", "type", "none"}

func (m pasteMethod) String() string {
	if int(m) < len(pasteNames) {
		return pasteNames[m]
	}
	return fmt.Sprintf("method(%d)", uint8(m))
}

// parsePasteMethod accepts the config spelling of a concrete method. "default"
// is deliberately not accepted: a config cannot default to itself.
func parsePasteMethod(s string) (pasteMethod, error) {
	s = strings.ToLower(strings.TrimSpace(s))
	for i := pasteCtrlV; i <= pasteMethodMax; i++ {
		if pasteNames[i] == s {
			return i, nil
		}
	}
	return 0, fmt.Errorf("unknown paste method %q (want %s)", s, strings.Join(pasteNames[1:], ", "))
}

var (
	errClipMagic    = errors.New("bad magic")
	errClipVersion  = errors.New("unsupported version")
	errClipOp       = errors.New("unsupported op")
	errClipMethod   = errors.New("unknown paste method")
	errClipReserved = errors.New("reserved byte not zero")
	errClipTooLarge = errors.New("payload too large")
	errClipToken    = errors.New("token mismatch")
	errClipText     = errors.New("text is not valid UTF-8 without NUL")
)

type clipHeader struct {
	method pasteMethod
	length uint32
	token  [tokenLen]byte
}

// parseClipHeader validates a request header. It does not check the token, so
// the caller can reject before reading any payload.
func parseClipHeader(h []byte) (clipHeader, error) {
	if len(h) < clipHeaderLen {
		return clipHeader{}, io.ErrUnexpectedEOF
	}
	if [4]byte(h[0:4]) != clipMagic {
		return clipHeader{}, errClipMagic
	}
	if h[4] != clipVersion {
		return clipHeader{}, errClipVersion
	}
	if h[5] != clipOpSetText {
		return clipHeader{}, errClipOp
	}
	if h[6] > byte(pasteMethodMax) {
		return clipHeader{}, errClipMethod
	}
	if h[7] != 0 {
		return clipHeader{}, errClipReserved
	}
	n := binary.BigEndian.Uint32(h[8:12])
	if n > maxClipboardLen {
		return clipHeader{}, errClipTooLarge
	}
	hd := clipHeader{method: pasteMethod(h[6]), length: n}
	copy(hd.token[:], h[12:44])
	return hd, nil
}

func (h clipHeader) checkToken(want [tokenLen]byte) error {
	if subtle.ConstantTimeCompare(h.token[:], want[:]) != 1 {
		return errClipToken
	}
	return nil
}

func validClipText(b []byte) bool {
	if !utf8.Valid(b) {
		return false
	}
	for _, c := range b {
		if c == 0 {
			return false
		}
	}
	return true
}

// encodeClipFrame builds a complete request. The Android app writes the same
// layout (ClipboardFrame.kt); clipboard-vectors.txt pins both to the same bytes.
func encodeClipFrame(method pasteMethod, token [tokenLen]byte, text []byte) ([]byte, error) {
	if len(text) > maxClipboardLen {
		return nil, errClipTooLarge
	}
	if method > pasteMethodMax {
		return nil, errClipMethod
	}
	if !validClipText(text) {
		return nil, errClipText
	}
	b := make([]byte, clipHeaderLen+len(text))
	copy(b[0:4], clipMagic[:])
	b[4] = clipVersion
	b[5] = clipOpSetText
	b[6] = byte(method)
	binary.BigEndian.PutUint32(b[8:12], uint32(len(text)))
	copy(b[12:44], token[:])
	copy(b[clipHeaderLen:], text)
	return b, nil
}

// statusFor maps a parse error to the response byte.
func statusFor(err error) byte {
	switch err {
	case errClipTooLarge:
		return clipTooLarge
	case errClipToken:
		return clipAuth
	}
	return clipMalformed
}
