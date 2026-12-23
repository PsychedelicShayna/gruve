package main

import (
	"encoding/binary"
	"math"
	"net"
	"sort"
	"strconv"
	"sync"
	"time"
)

type receipt struct {
	at  time.Time
	seq uint32
}
type healthError struct {
	at                 time.Time
	component, message string
}
type healthState struct {
	mu                                         sync.Mutex
	started                                    time.Time
	cfg                                        *config
	udp, loop, output                          string
	peer                                       string
	receipts                                   [256]receipt
	next                                       int
	received, written, dropped, late, rejected uint64
	noConsumerFrames                           uint64
	last                                       receipt
	levelUntil, levelAt                        time.Time
	peak, rms                                  float64
	errors                                     map[string]healthError
}

func newHealth(cfg *config) *healthState {
	return &healthState{started: time.Now(), cfg: cfg, udp: "disabled", loop: "disabled", output: "disabled", errors: make(map[string]healthError)}
}

func (h *healthState) state(udp, loop, output string) {
	h.mu.Lock()
	defer h.mu.Unlock()
	if udp != "" {
		h.udp = udp
	}
	if loop != "" {
		h.loop = loop
	}
	if output != "" {
		h.output = output
	}
}

func (h *healthState) outputState() string {
	h.mu.Lock()
	defer h.mu.Unlock()
	return h.output
}
func (h *healthState) fail(component string, err error) {
	if err == nil {
		return
	}
	message := err.Error()
	if len(message) > 512 {
		message = message[:512]
	}
	h.mu.Lock()
	defer h.mu.Unlock()
	h.errors[component] = healthError{time.Now(), component, message}
}
func (h *healthState) count(kind string) {
	h.mu.Lock()
	defer h.mu.Unlock()
	switch kind {
	case "written":
		h.written++
		h.output = "ready"
	case "dropped":
		h.dropped++
		h.output = "backpressured"
	case "no_consumer":
		h.noConsumerFrames++
		h.output = "no_consumer"
	case "late":
		h.late++
	case "rejected":
		h.rejected++
	}
}

func (h *healthState) accept(peer string, seq uint32, pcm []byte, now time.Time) {
	h.mu.Lock()
	defer h.mu.Unlock()
	if peer != h.peer || now.Sub(h.last.at) >= 2*time.Second {
		h.receipts = [256]receipt{}
		h.next = 0
		h.levelAt = time.Time{}
	}
	h.peer = peer
	h.received++
	h.last = receipt{now, seq}
	h.receipts[h.next] = h.last
	h.next = (h.next + 1) % len(h.receipts)
	if now.Before(h.levelUntil) && len(pcm) >= 2 {
		peak, sum := 0.0, 0.0
		for i := 0; i+1 < len(pcm); i += 2 {
			v := float64(int16(binary.LittleEndian.Uint16(pcm[i:i+2]))) / 32768
			sum += v * v
			peak = math.Max(peak, math.Abs(v))
		}
		h.peak = dbfs(peak)
		h.rms = dbfs(math.Sqrt(sum / float64(len(pcm)/2)))
		h.levelAt = now
	}
}
func dbfs(v float64) float64 {
	if v <= 0 {
		return -96
	}
	return math.Max(-96, 20*math.Log10(v))
}

func (h *healthState) snapshot(remote net.Addr, q portalRequest) map[string]any {
	now := time.Now()
	h.mu.Lock()
	defer h.mu.Unlock()
	if q.data[2]&2 != 0 {
		h.levelUntil = now.Add(3 * time.Second)
	}
	ip, _, _ := net.SplitHostPort(remote.String())
	peerIP, peerPort, _ := net.SplitHostPort(h.peer)
	port := binary.BigEndian.Uint16(q.data[:2])
	seq := binary.BigEndian.Uint32(q.data[4:8])
	matches := port != 0 && net.ParseIP(ip).Equal(net.ParseIP(peerIP)) && peerPort == strconv.Itoa(int(port)) && !h.last.at.IsZero() && now.Sub(h.last.at) < 2*time.Second
	recent, seen := 0, false
	for _, r := range h.receipts {
		if !r.at.IsZero() && now.Sub(r.at) < 2*time.Second {
			recent++
			if matches && q.data[2]&1 != 0 && seq == r.seq {
				seen = true
			}
		}
	}
	var age, lastSeq, levels any
	if !h.last.at.IsZero() {
		age = now.Sub(h.last.at).Milliseconds()
		lastSeq = h.last.seq
	}
	if !h.levelAt.IsZero() && now.Sub(h.levelAt) < 3*time.Second {
		levels = map[string]any{"peak_dbfs": h.peak, "rms_dbfs": h.rms, "age_ms": now.Sub(h.levelAt).Milliseconds()}
	}
	errorFor := func(names ...string) any {
		var latest healthError
		for _, name := range names {
			e := h.errors[name]
			if e.at.After(latest.at) {
				latest = e
			}
		}
		if latest.at.IsZero() {
			return nil
		}
		return map[string]any{"component": latest.component, "message": latest.message, "age_ms": now.Sub(latest.at).Milliseconds()}
	}
	backend := "disabled"
	if h.cfg.Input {
		backend = "x11"
	}
	actions := make([]string, 0, len(h.cfg.InputActions))
	for name := range h.cfg.InputActions {
		actions = append(actions, name)
	}
	sort.Strings(actions)
	return map[string]any{
		"daemon_version": "0.5.0", "uptime_ms": now.Sub(h.started).Milliseconds(),
		"audio":     map[string]any{"udp": h.udp, "receive_loop": h.loop, "output": h.output, "source_name": h.cfg.SourceName, "rate": h.cfg.Rate, "channels": h.cfg.Channels, "window_ms": 2000, "peer_matches": matches, "sequence_seen": seen, "token_accepted": true, "accepted_recent": recent, "last_packet_age_ms": age, "last_sequence": lastSeq, "received_total": strconv.FormatUint(h.received, 10), "written_total": strconv.FormatUint(h.written, 10), "dropped_total": strconv.FormatUint(h.dropped, 10), "no_consumer_frames": strconv.FormatUint(h.noConsumerFrames, 10), "late_total": strconv.FormatUint(h.late, 10), "rejected_total": strconv.FormatUint(h.rejected, 10), "levels": levels, "last_error": errorFor("udp", "fifo")},
		"clipboard": map[string]any{"enabled": h.cfg.Clipboard, "last_error": errorFor("clipboard")},
		"input":     map[string]any{"enabled": h.cfg.Input, "backend": backend, "actions": actions, "last_error": errorFor("input")},
	}
}
