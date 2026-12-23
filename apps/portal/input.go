package main

import (
	"context"
	"fmt"
	"net"
	"net/netip"
	"os"
	"os/exec"
	"strconv"
	"sync"
	"time"
)

func inputArgs(q portalRequest, held *[4]bool) ([]string, error) {
	switch q.op {
	case portalMove:
		x, y, ok := inputMotion(q)
		if !ok {
			return nil, fmt.Errorf("motion out of range")
		}
		return []string{"mousemove_relative", "--", strconv.Itoa(int(x)), strconv.Itoa(int(y))}, nil
	case portalButton:
		b, a := q.data[0], q.data[1]
		// 1-3 are pointer buttons (press, release or click); 4-7 are X11 scroll
		// up/down/left/right and only ever click, since a held wheel means nothing.
		if b < 1 || b > 7 || a > 2 || (b > 3 && a != 2) {
			return nil, fmt.Errorf("invalid button")
		}
		if a == 2 {
			if b <= 3 && held[b] {
				return nil, fmt.Errorf("button already held")
			}
			return []string{"click", "--delay", "0", strconv.Itoa(int(b))}, nil
		}
		down := a == 1
		if held[b] == down {
			return nil, nil
		}
		if down {
			return []string{"mousedown", strconv.Itoa(int(b))}, nil
		}
		return []string{"mouseup", strconv.Itoa(int(b))}, nil
	}
	return nil, fmt.Errorf("unsupported input operation")
}

type inputSourceHost struct {
	name      string
	addresses []netip.Addr
}

type inputServer struct {
	control        *clipServer
	token          [32]byte
	mu             sync.Mutex
	active         net.Conn
	closed         bool
	workers        sync.WaitGroup
	sourceIPs      map[netip.Addr]struct{}
	sourceHosts    []inputSourceHost
	sourceMu       sync.Mutex
	sourceResolver *net.Resolver
	received       func(portalRequest, time.Time) // optional latency measurement hook
	written        func(string)                   // optional injector write-count hook
}

func newInputServer(control *clipServer) *inputServer {
	token, _ := tokenField(control.cfg.InputToken)
	server := &inputServer{
		control:        control,
		token:          token,
		sourceIPs:      make(map[netip.Addr]struct{}),
		sourceResolver: net.DefaultResolver,
	}
	seenHosts := make(map[string]bool)
	for _, peer := range control.cfg.InputAllow {
		if address, err := netip.ParseAddr(peer); err == nil {
			server.sourceIPs[address.Unmap()] = struct{}{}
		} else if !seenHosts[peer] {
			server.sourceHosts = append(server.sourceHosts, inputSourceHost{name: peer})
			seenHosts[peer] = true
		}
	}
	return server
}
func (s *inputServer) allowsSource(peer net.Addr) bool {
	remote, ok := peer.(*net.TCPAddr)
	if !ok {
		return false
	}
	source := remote.AddrPort().Addr().Unmap()
	if _, ok := s.sourceIPs[source]; ok {
		return true
	}
	if len(s.sourceHosts) == 0 {
		return false
	}
	// Both listeners share this cache. Serialize refreshes so a slow older lookup
	// cannot overwrite newer addresses, without blocking session ownership.
	s.sourceMu.Lock()
	defer s.sourceMu.Unlock()
	// One budget covers every hostname and both A and AAAA queries. Even two
	// concurrent listeners waiting on a refresh stay below the phone's 4 s TLS
	// handshake deadline. Literal peers never wait on DNS.
	ctx, cancel := context.WithTimeout(context.Background(), time.Second)
	defer cancel()
	for i := range s.sourceHosts {
		host := &s.sourceHosts[i]
		addresses, err := s.sourceResolver.LookupNetIP(ctx, "ip", host.name)
		if err == nil && len(addresses) != 0 {
			host.addresses = addresses
		}
		// Failed or empty lookups retain only this hostname's last good answer.
		// Before its first success, the empty cache fails closed.
		for _, address := range host.addresses {
			if source == address.Unmap() {
				return true
			}
		}
	}
	return false
}

func (s *inputServer) serve(ln net.Listener) {
	for {
		c, err := ln.Accept()
		if err != nil {
			return
		}
		if !s.allowsSource(c.RemoteAddr()) {
			logf("input: rejected TCP peer %s: outside input_allow", c.RemoteAddr())
			c.Close()
			continue
		}
		s.mu.Lock()
		if s.closed {
			s.mu.Unlock()
			c.Close()
			continue
		}
		s.workers.Add(1)
		s.mu.Unlock()
		go func() { defer s.workers.Done(); s.handle(c) }()
	}
}
func (s *inputServer) close() {
	s.mu.Lock()
	s.closed = true
	if s.active != nil {
		s.active.Close()
	}
	s.mu.Unlock()
	s.workers.Wait()
}
func (s *inputServer) handle(c net.Conn) {
	defer c.Close()
	if !acceptTLS(c) {
		return
	}
	c.SetDeadline(time.Now().Add(2 * time.Second))
	var owner *phonePermit
	var sessionToken [tokenLen]byte
	q, status := readPortalAuth(c, func(got [tokenLen]byte) bool {
		var ok bool
		owner, ok = s.control.phones.authorize(got, s.token, true)
		if ok {
			sessionToken = got
		}
		return ok
	})
	if !owner.valid() {
		status = clipAuth
	}
	if status != clipOK {
		portalError(c, q.op, status, "input authentication/protocol rejected")
		return
	}
	if q.op != portalOpen {
		portalError(c, q.op, portalNotOpen, "open input first")
		return
	}
	lifetime := owner.context()
	stopConn := context.AfterFunc(lifetime, func() { c.Close() })
	defer stopConn()
	// The pinned TLS connection and input token authenticate the phone, not its
	// DHCP address. Unauthenticated clients must never reserve the input session.
	s.mu.Lock()
	if s.closed || s.active != nil {
		s.mu.Unlock()
		portalError(c, q.op, clipBusy, "input session already active")
		return
	}
	s.active = c
	s.mu.Unlock()
	defer func() {
		s.mu.Lock()
		s.active = nil
		s.mu.Unlock()
	}()
	sess, err := s.control.dt.resolve()
	if err != nil || sess.kind != sessX11 {
		if err == nil {
			err = fmt.Errorf("input requires an X11 session")
		}
		s.control.health.fail("input", err)
		portalError(c, q.op, clipSetFailed, "input requires a usable X11 session")
		return
	}
	tool, ok := s.control.dt.look("xdotool")
	if !ok {
		s.control.health.fail("input", fmt.Errorf("xdotool missing"))
		portalError(c, q.op, clipSetFailed, "xdotool missing")
		return
	}
	injector := &inputInjector{tool: tool, sess: sess, written: s.written}
	var held [4]bool
	defer func() {
		defer injector.close()
		// Releases take priority between physical clipboard commands.
		s.control.dt.releases.Lock()
		defer s.control.dt.releases.Unlock()
		if err := injector.cleanup(&held); err != nil {
			s.control.health.fail("input", err)
			logf("input cleanup: %v", err)
		}
	}()
	if err := injector.start(); err != nil {
		s.control.health.fail("input", err)
		portalError(c, q.op, clipSetFailed, "input injector unavailable")
		return
	}
	if !owner.valid() {
		return
	}
	if err = replyPortal(c, q.op, clipOK, map[string]any{"idle_timeout_ms": 3000, "backend": "x11"}); err != nil {
		return
	}
	peer := c.RemoteAddr().String()
	logf("input: authenticated OPEN accepted from TCP peer %s", peer)
	reason := "connection closed by phone"
	defer func() {
		if !owner.valid() {
			reason = "phone access revoked"
		}
		logf("input: tcp session %s ended: %s", peer, reason)
	}()
	// The 2 s handshake deadline must not outlive OPEN: it also bounded every
	// later reply write, so the first event after 2 s silently killed the
	// session. The reader sets its own read deadlines; writes get a fresh
	// bound per event below.
	c.SetDeadline(time.Time{})
	events := make(chan inputEvent, inputEventBuffer)
	stop := make(chan struct{})
	readerDone := make(chan struct{})
	go func() {
		defer close(readerDone)
		readInputEvents(c, sessionToken, events, stop, s.received)
	}()
	defer func() { close(stop); c.Close(); <-readerDone }()
	var pending *inputEvent
	for {
		var event inputEvent
		if pending != nil {
			event, pending = *pending, nil
		} else {
			var ok bool
			// Heartbeats alone must not keep a session whose injector died: held keys
			// and buttons are released only when this loop returns.
			select {
			case event, ok = <-events:
				if !ok {
					reason = "reader stopped (idle timeout or disconnect)"
					return
				}
			case <-injector.done:
				if !owner.valid() {
					return
				}
				s.control.health.fail("input", fmt.Errorf("xdotool exited"))
				reason = "input injector exited"
				return
			}
		}
		if !owner.valid() {
			reason = "phone access revoked"
			return
		}
		q, status = event.q, event.status
		c.SetWriteDeadline(time.Now().Add(2 * time.Second))
		if status != clipOK {
			portalError(c, q.op, status, "input protocol rejected")
			reason = fmt.Sprintf("protocol status %d on op %d", status, q.op)
			return
		}
		if q.op == portalClose {
			_ = replyPortal(c, q.op, clipOK, nil)
			reason = "closed by phone (CLOSE)"
			return
		}
		if q.op == portalHeartbeat {
			if err := replyPortal(c, q.op, clipOK, nil); err != nil {
				reason = "heartbeat reply: " + err.Error()
				return
			}
			continue
		}
		if q.op == portalText || q.op == portalAction {
			var argv []string
			if q.op == portalAction {
				argv = s.control.cfg.InputActions[string(q.body)]
				if len(argv) == 0 {
					portalError(c, q.op, clipMalformed, "input action not configured")
					continue
				}
			}
			if !s.control.mu.TryLock() {
				portalError(c, q.op, clipBusy, "desktop busy; input closed")
				reason = "desktop busy"
				return
			}
			if !owner.valid() {
				s.control.mu.Unlock()
				return
			}
			if q.op == portalText {
				// Each barrier lets xdotool complete key-up and restore modifiers.
				// Killing a healthy process between key events can leave keys down.
				err = typeInChunks(lifetime, q.body, 4, injector.typeText)
			} else {
				err = injector.barrier()
				if err == nil {
					err = runInputAction(lifetime, sess, argv)
				}
			}
			s.control.mu.Unlock()
			if !owner.valid() {
				return
			}
			c.SetWriteDeadline(time.Now().Add(2 * time.Second))
			if err != nil {
				s.control.health.fail("input", fmt.Errorf("input operation failed"))
				portalError(c, q.op, clipSetFailed, "input operation failed")
				reason = "input operation failed"
				return
			}
			if err := replyPortal(c, q.op, clipOK, nil); err != nil {
				reason = "reply failed"
				return
			}
			continue
		}
		var args []string
		var key inputKey
		if q.op == portalKey {
			key, err = decodeInputKey(q)
		} else {
			args, err = inputArgs(q, &held)
		}
		if err != nil {
			portalError(c, q.op, clipMalformed, err.Error())
			reason = "rejected event: " + err.Error()
			return
		}
		replies := 1
		if q.op == portalMove {
			args, replies, pending = coalesceInputMotion(q, events)
		}
		if q.op == portalKey || len(args) > 0 {
			if !s.control.mu.TryLock() {
				portalError(c, q.op, clipBusy, "desktop busy; input closed")
				reason = "desktop busy"
				return
			}
			if !owner.valid() {
				s.control.mu.Unlock()
				return
			}
			// Track a pending down before writing: a broken pipe may be uncertain.
			if q.op == portalButton && q.data[0] <= 3 && q.data[1] != 0 {
				held[q.data[0]] = true
			}
			if q.op == portalKey {
				err = injector.key(key)
			} else if owner != nil {
				// One coalesced pointer operation at most may be in flight.
				// Settle held state only after the child confirms completion.
				err = injector.run(append(args, "getmouselocation", "--shell"))
				if err == nil {
					err = injector.awaitBarrier(2 * time.Second)
				}
			} else {
				err = injector.run(args)
			}
			if err == nil {
				if q.op == portalButton && q.data[0] <= 3 && q.data[1] != 1 {
					held[q.data[0]] = false
				}
			}
			s.control.mu.Unlock()
			if !owner.valid() {
				return
			}
			if err != nil {
				s.control.health.fail("input", err)
				portalError(c, q.op, clipSetFailed, err.Error())
				reason = "injector: " + err.Error()
				return
			}
		}
		for n := 0; n < replies; n++ {
			if err := replyPortal(c, q.op, clipOK, nil); err != nil {
				reason = "reply: " + err.Error()
				return
			}
		}
	}
}

func runInputAction(lifetime context.Context, sess session, argv []string) error {
	// An action may itself issue a key chord. Deny undispatched actions
	// but allow one started command to finish under the original timeout.
	if err := lifetime.Err(); err != nil {
		return err
	}
	ctx, cancel := context.WithTimeout(context.WithoutCancel(lifetime), 2*time.Second)
	defer cancel()
	cmd := exec.CommandContext(ctx, argv[0], argv[1:]...)
	cmd.Env = overlayEnv(os.Environ(), sess.env)
	// Default nil output streams discard command output; neither secrets nor
	// operator argv are exposed to the phone or written to the journal.
	if err := cmd.Run(); err != nil {
		return fmt.Errorf("configured input action failed")
	}
	return nil
}
