package main

import (
	"bytes"
	"io"
	"net"
	"net/netip"
	"os"
	"strconv"
	"strings"
	"sync"
	"syscall"
	"testing"
	"time"
)

type audioStatsFixture struct {
	reader *os.File
	source *pipeSource
	health *healthState
	send   func(uint32)
	finish func() string
}

// The socket and FIFO are private; only the PipeWire demand state is controlled.
// No desktop source or physical phone is touched.
func newAudioStatsFixture(t *testing.T, cfg config, demand *sourceDemand) *audioStatsFixture {
	t.Helper()
	cfg.StatsEvery = time.Nanosecond
	udp, err := net.ListenPacket("udp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { udp.Close() })
	phone, err := net.Dial("udp", udp.LocalAddr().String())
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { phone.Close() })
	r, w, err := os.Pipe()
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { r.Close(); w.Close() })
	fd := int(w.Fd())
	if err := syscall.SetNonblock(fd, true); err != nil {
		t.Fatal(err)
	}
	var sessions audioSessions
	grant, err := sessions.grant(netip.MustParseAddr("127.0.0.1"), &cfg, time.Now())
	if err != nil {
		t.Fatal(err)
	}
	logReader, logWriter, err := os.Pipe()
	if err != nil {
		t.Fatal(err)
	}
	previousStderr := os.Stderr
	os.Stderr = logWriter
	f := &audioStatsFixture{reader: r, source: &pipeSource{fd: fd, demand: demand}, health: newHealth(&cfg)}
	done := make(chan error, 1)
	go func() { done <- run(udp, f.source, &cfg, &sessions, f.health) }()
	var once sync.Once
	var logs string
	f.finish = func() string {
		once.Do(func() {
			udp.Close()
			select {
			case err := <-done:
				if err == nil || !strings.Contains(err.Error(), "closed network connection") {
					t.Errorf("receiver exit: %v", err)
				}
			case <-time.After(time.Second):
				t.Error("receiver did not stop after socket close")
			}
			os.Stderr = previousStderr
			logWriter.Close()
			data, err := io.ReadAll(logReader)
			if err != nil {
				t.Error(err)
			}
			logs = string(data)
			logReader.Close()
		})
		return logs
	}
	t.Cleanup(func() { f.finish() })
	pcm := bytes.Repeat([]byte{1, 2}, 960)
	f.send = func(seq uint32) {
		t.Helper()
		if _, err := phone.Write(testSeal(t, grant, seq, pcm)); err != nil {
			t.Fatal(err)
		}
	}
	return f
}

func waitAudioStats(t *testing.T, h *healthState, ready func(map[string]any) bool) map[string]any {
	t.Helper()
	deadline := time.Now().Add(time.Second)
	for {
		a := h.snapshot(&net.TCPAddr{IP: net.IPv4(127, 0, 0, 1)}, portalRequest{})["audio"].(map[string]any)
		if ready(a) {
			return a
		}
		if time.Now().After(deadline) {
			t.Fatalf("audio counters did not reach expected state: %v", a)
		}
		time.Sleep(time.Millisecond)
	}
}

func loggedAudioWindow(logs string, matches func(map[string]string) bool) bool {
	for _, line := range strings.Split(logs, "\n") {
		fields := make(map[string]string)
		for _, field := range strings.Fields(line) {
			if k, v, ok := strings.Cut(field, "="); ok {
				fields[k] = v
			}
		}
		if _, ok := fields["frames"]; ok && matches(fields) {
			return true
		}
	}
	return false
}

func TestAudioStatsAllDropWindow(t *testing.T) {
	cfg := defaultConfig()
	cfg.MaxBuffer = time.Nanosecond // No complete PCM frame fits the latency cap.
	f := newAudioStatsFixture(t, cfg, nil)
	f.send(0)
	waitAudioStats(t, f.health, func(a map[string]any) bool { return a["dropped_total"] == "1" })
	f.send(1) // Flush the previous all-drop window before counting this frame.
	a := waitAudioStats(t, f.health, func(a map[string]any) bool { return a["dropped_total"] == "2" })
	if a["received_total"] != "2" || a["written_total"] != "0" || a["no_consumer_frames"] != "0" || a["output"] != "backpressured" {
		t.Fatalf("consumed-source overflow accounting: %v", a)
	}
	if q, err := f.source.buffered(); err != nil || q != 0 {
		t.Fatalf("overflow unexpectedly wrote PCM: queued=%d err=%v", q, err)
	}
	logs := f.finish()
	if !loggedAudioWindow(logs, func(v map[string]string) bool {
		drops, _ := strconv.Atoi(v["dropped"])
		return v["frames"] == "0" && drops > 0 && v["rejected"] == "0" && v["output"] == "backpressured"
	}) {
		t.Fatalf("all-drop interval was invisible: %s", logs)
	}
}

func TestAudioNoConsumerWindow(t *testing.T) {
	demand := newTestSourceDemand(t, false)
	f := newAudioStatsFixture(t, defaultConfig(), demand)
	f.send(0)
	a := waitAudioStats(t, f.health, func(a map[string]any) bool { return a["no_consumer_frames"] == "1" })
	if a["output"] != "no_consumer" || a["received_total"] != "1" || a["written_total"] != "0" || a["dropped_total"] != "0" {
		t.Fatalf("idle source was misclassified: %v", a)
	}
	if q, err := f.source.buffered(); err != nil || q != 0 {
		t.Fatalf("idle source retained stale PCM: queued=%d err=%v", q, err)
	}
	f.send(1) // The preceding no-consumer-only interval must also be visible.
	waitAudioStats(t, f.health, func(a map[string]any) bool { return a["no_consumer_frames"] == "2" })
	setTestSourceDemandRunning(t, demand, true)
	f.send(2)
	a = waitAudioStats(t, f.health, func(a map[string]any) bool { return a["written_total"] == "1" })
	if a["output"] != "ready" || a["dropped_total"] != "0" || a["no_consumer_frames"] != "2" {
		t.Fatalf("consumer did not recover cleanly: %v", a)
	}
	if err := f.reader.SetReadDeadline(time.Now().Add(time.Second)); err != nil {
		t.Fatal(err)
	}
	pcm := make([]byte, 1920)
	if _, err := io.ReadFull(f.reader, pcm); err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(pcm, bytes.Repeat([]byte{1, 2}, 960)) {
		t.Fatal("consumer received stale or corrupted PCM")
	}
	setTestSourceDemandRunning(t, demand, false)
	f.send(3)
	a = waitAudioStats(t, f.health, func(a map[string]any) bool { return a["no_consumer_frames"] == "3" })
	if a["received_total"] != "4" || a["written_total"] != "1" || a["dropped_total"] != "0" || a["output"] != "no_consumer" {
		t.Fatalf("consumer detach accounting: %v", a)
	}
	logs := f.finish()
	if !loggedAudioWindow(logs, func(v map[string]string) bool {
		idle, _ := strconv.Atoi(v["no_consumer_frames"])
		return v["frames"] == "0" && v["dropped"] == "0" && idle > 0 && v["output"] == "no_consumer"
	}) {
		t.Fatalf("no-consumer interval was invisible: %s", logs)
	}
}
