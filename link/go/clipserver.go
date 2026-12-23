package main

import (
	"bufio"
	"context"
	"errors"
	"io"
	"net"
	"strconv"
	"sync"
	"time"
)

const (
	clipConnTimeout = 10 * time.Second // whole request, header to response
	clipMaxConns    = 8
)

// clipServer accepts clipboard control connections. It never touches the audio
// path: a failure here is logged and answered, and audio keeps running.
type clipServer struct {
	cfg      *config
	token    [tokenLen]byte
	dt       *desktop
	logf     func(format string, args ...any)
	health   *healthState
	sessions audioSessions
	phones   *phoneRegistry

	mu   sync.Mutex    // one set+paste at a time, in arrival order
	slot chan struct{} // limits concurrent connections
}

func newClipServer(cfg *config, token [tokenLen]byte, dt *desktop) *clipServer {
	return &clipServer{cfg: cfg, token: token, dt: dt, logf: logf, health: newHealth(cfg), slot: make(chan struct{}, clipMaxConns)}
}

func (s *clipServer) serve(ln net.Listener) {
	for {
		c, err := ln.Accept()
		if err != nil {
			if errors.Is(err, net.ErrClosed) {
				return
			}
			s.logf("clipboard: accept: %v", err)
			time.Sleep(100 * time.Millisecond)
			continue
		}
		select {
		case s.slot <- struct{}{}:
			go func() {
				defer func() { <-s.slot }()
				s.handle(c)
			}()
		default:
			c.Close()
		}
	}
}

func (s *clipServer) handle(c net.Conn) {
	defer c.Close()
	if !acceptTLS(c) {
		return
	}
	c.SetDeadline(time.Now().Add(2 * time.Second))
	r := bufio.NewReader(c)
	magic, err := r.Peek(4)
	if err != nil {
		return
	}
	if string(magic) == "VPCT" {
		var owner *phonePermit
		q, status := readPortalAuth(r, func(got [tokenLen]byte) bool {
			var ok bool
			owner, ok = s.phones.authorize(got, s.token, false)
			return ok
		})
		if !owner.valid() {
			status = clipAuth
		}
		if status != clipOK {
			portalError(c, q.op, status, "health authentication/protocol rejected")
			return
		}
		if q.op == portalAudio {
			grant, err := s.sessions.grantFor(owner, remoteIP(c.RemoteAddr()), s.cfg, time.Now())
			if err != nil {
				portalError(c, q.op, clipBusy, "audio session unavailable")
				return
			}
			_ = replyPortal(c, q.op, clipOK, grant)
			return
		}
		if q.op != portalHealth {
			portalError(c, q.op, portalUnsupported, "input requires its separate listener")
			return
		}
		if !s.cfg.Health || s.cfg.Token == "" {
			portalError(c, q.op, clipDisabled, "health disabled")
			return
		}
		_ = replyPortal(c, q.op, clipOK, s.health.snapshot(c.RemoteAddr(), q))
		return
	}
	c.SetDeadline(time.Now().Add(clipConnTimeout))
	st, summary := s.process(r)
	if st != clipOK {
		s.logf("clipboard: %s from %s: %s", summary, c.RemoteAddr(), clipStatusText(st))
	} else {
		s.logf("clipboard: %s from %s", summary, c.RemoteAddr())
	}
	// The paste may have taken longer than the read deadline (typing is slow).
	c.SetWriteDeadline(time.Now().Add(5 * time.Second))
	c.Write([]byte{st})
}

// process reads one request and acts on it. The token is checked on the header
// alone, so an unauthenticated peer cannot make the daemon read a megabyte.
func (s *clipServer) process(r io.Reader) (status byte, summary string) {
	var owner *phonePermit
	defer func() {
		if status != clipOK && status != clipAuth && owner.valid() {
			s.health.fail("clipboard", errors.New(summary))
		}
	}()
	hdr := make([]byte, clipHeaderLen)
	if _, err := io.ReadFull(r, hdr); err != nil {
		return clipMalformed, "short header (" + err.Error() + ")"
	}
	h, err := parseClipHeader(hdr)
	if err != nil {
		return statusFor(err), "rejected: " + err.Error()
	}
	owner, ok := s.phones.authorize(h.token, s.token, false)
	if !ok {
		return clipAuth, "rejected"
	}
	if !s.cfg.Clipboard {
		return clipDisabled, "rejected"
	}
	text := make([]byte, h.length)
	if _, err := io.ReadFull(r, text); err != nil {
		return clipMalformed, "short payload (" + err.Error() + ")"
	}
	if !validClipText(text) {
		return clipMalformed, "rejected: " + errClipText.Error()
	}
	method := h.method
	if method == pasteDefault {
		method = s.cfg.PasteMethod
	}
	return s.applyFor(owner, method, text)
}

// applyFor sets the clipboard and then pastes, holding the lock so two phones
// (or two taps) cannot interleave one request's set with another's paste.
func (s *clipServer) applyFor(owner *phonePermit, method pasteMethod, text []byte) (byte, string) {
	s.mu.Lock()
	defer s.mu.Unlock()

	sess, err := s.dt.resolve()
	if err != nil {
		s.logf("clipboard: %v", err)
		return clipSetFailed, "set failed"
	}
	if !owner.valid() {
		return clipAuth, "rejected"
	}
	if err := s.dt.setClipboard(sess, text); err != nil {
		s.logf("clipboard: set on %s: %v", sess.kind, err)
		return clipSetFailed, "set failed"
	}
	// The clipboard has already changed. A canceled paste must report
	// that distinction to the phone, even on a concurrent revocation.
	if method != pasteNone && !owner.valid() {
		return clipPasteFailed, "clipboard set, paste canceled"
	}
	if err := s.dt.paste(owner.context(), sess, method, text); err != nil {
		s.logf("clipboard: paste %s on %s: %v", method, sess.kind, err)
		return clipPasteFailed, "clipboard set (" + strconv.Itoa(len(text)) + " bytes), paste failed"
	}
	return clipOK, "clipboard set (" + strconv.Itoa(len(text)) + " bytes), paste " + method.String() + " on " + sess.kind.String()
}

// pasteNow runs a paste method against whatever is on the clipboard already;
// it is what `voiceportald paste` does, for binding to a hotkey. The type
// method reads the clipboard text first.
func (s *clipServer) pasteNow(method pasteMethod) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	sess, err := s.dt.resolve()
	if err != nil {
		return err
	}
	var text []byte
	if method == pasteType {
		if text, err = s.dt.getClipboard(sess); err != nil {
			return err
		}
	}
	return s.dt.paste(context.Background(), sess, method, text)
}
