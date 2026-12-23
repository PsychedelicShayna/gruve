package main

import (
	"bufio"
	"fmt"
	"os"
	"os/exec"
	"sort"
	"strings"
	"testing"
	"time"
)

func TestInputLatencyMeasurement(t *testing.T) {
	if os.Getenv("VOICEPORTAL_INPUT_LATENCY") != "1" {
		t.Skip("set VOICEPORTAL_INPUT_LATENCY=1 for scratch-Xvfb latency measurements")
	}
	x := startScratchX(t)
	events := make(chan time.Time, 100)
	cmd := exec.Command("xev", "-display", x.display, "-name", "Latency Tester", "-event", "keyboard")
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	defer func() { cmd.Process.Kill(); cmd.Wait() }()
	go func() {
		scanner := bufio.NewScanner(stdout)
		for scanner.Scan() {
			if strings.HasPrefix(scanner.Text(), "KeyPress event") {
				events <- time.Now()
			}
		}
	}()
	x.focus(t, "Latency Tester")
	cfg := defaultConfig()
	cfg.Input = true
	if err := cfg.set("input_allow", "127.0.0.1"); err != nil {
		t.Fatal(err)
	}
	cfg.InputToken = fixtureInputToken
	cfg.SessionDisplay = x.display
	control := newClipServer(&cfg, [32]byte{}, newDesktop(&cfg))
	server := newInputServer(control)
	received := make(chan time.Time, 100)
	server.received = func(q portalRequest, at time.Time) {
		if q.op == portalKey {
			received <- at
		}
	}
	ln, err := testTLSListen(t)
	if err != nil {
		t.Fatal(err)
	}
	defer server.close()
	defer ln.Close()
	go server.serve(ln)
	c, err := testTLSDial(t, ln.Addr().String())
	if err != nil {
		t.Fatal(err)
	}
	defer c.Close()
	c.SetDeadline(time.Now().Add(20 * time.Second))
	c.Write(portalFrame(portalOpen, cfg.InputToken, nil))
	portalResponse(t, c, portalOpen)
	var latencies []float64
	var acknowledgements []float64
	for i := 0; i < 41; i++ {
		c.Write(portalFrame(portalKey, cfg.InputToken, []byte{0, 1, 0, 0}))
		status, result := portalResponse(t, c, portalKey)
		if status != clipOK {
			t.Fatalf("%d %v", status, result)
		}
		acknowledged := time.Now()
		var at, seen time.Time
		select {
		case at = <-received:
		case <-time.After(time.Second):
			t.Fatal("receipt timeout")
		}
		select {
		case seen = <-events:
		case <-time.After(time.Second):
			t.Fatal("event timeout")
		}
		if i > 0 {
			latencies = append(latencies, float64(seen.Sub(at))/float64(time.Millisecond))
		}
		if i > 0 {
			acknowledgements = append(acknowledgements, float64(acknowledged.Sub(at))/float64(time.Millisecond))
		}
	}
	sort.Float64s(latencies)
	t.Logf("daemon KEY receipt to xev KeyPress, n=%d warm samples: min=%.3f median=%.3f p95=%.3f max=%.3f ms", len(latencies), latencies[0], latencies[len(latencies)/2], latencies[len(latencies)*95/100], latencies[len(latencies)-1])
	sort.Float64s(acknowledgements)
	t.Logf("daemon KEY receipt to TCP ACK: median=%.3f p95=%.3f ms", acknowledgements[20], acknowledgements[38])
	sess, err := control.dt.resolve()
	if err != nil {
		t.Fatal(err)
	}
	tool, _ := control.dt.look("xdotool")
	for _, args := range [][]string{{"key", "--delay", "0", "--clearmodifiers", "a"}, {"key", "--delay", "0", "a"}} {
		var times []float64
		for i := 0; i < 40; i++ {
			at := time.Now()
			child := exec.Command(tool, args...)
			child.Env = overlayEnv(os.Environ(), sess.env)
			if err := child.Run(); err != nil {
				t.Fatal(err)
			}
			select {
			case seen := <-events:
				times = append(times, float64(seen.Sub(at))/float64(time.Millisecond))
			case <-time.After(time.Second):
				t.Fatal("key timeout")
			}
		}
		sort.Float64s(times)
		t.Logf("fork %v: median=%.3f p95=%.3f ms", args, times[20], times[38])
	}
	// Prove that xdotool - accepts separate stdin writes without waiting for EOF.
	child := exec.Command(tool, "-")
	child.Env = overlayEnv(os.Environ(), sess.env)
	stdin, err := child.StdinPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := child.Start(); err != nil {
		t.Fatal(err)
	}
	defer func() { stdin.Close(); child.Process.Kill(); child.Wait() }()
	for i := 0; i < 2; i++ {
		fmt.Fprintln(stdin, "key --delay 0 --clearmodifiers a")
		select {
		case <-events:
		case <-time.After(time.Second):
			t.Fatal("xdotool - did not execute before EOF")
		}
	}
	t.Log("xdotool - executed two separately written commands before EOF")
	for _, line := range []string{"key --delay 0 --clearmodifiers a", "key --delay 0 a"} {
		var samples []float64
		for i := 0; i < 41; i++ {
			at := time.Now()
			fmt.Fprintln(stdin, line)
			select {
			case seen := <-events:
				if i > 0 {
					samples = append(samples, float64(seen.Sub(at))/float64(time.Millisecond))
				}
			case <-time.After(time.Second):
				t.Fatal("persistent key timeout")
			}
		}
		sort.Float64s(samples)
		t.Logf("persistent %s: median=%.3f p95=%.3f ms", line, samples[20], samples[38])
	}
}
