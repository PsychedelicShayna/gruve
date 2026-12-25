package main

import (
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"sync"
	"syscall"
	"testing"
	"time"
)

func TestAClosedWindowIsNoLongerVisible(t *testing.T) {
	folder := t.TempDir()
	terminal := filepath.Join(folder, "terminal")
	if err := os.WriteFile(terminal, []byte("#!/bin/sh\nexec sleep 0.2\n"), 0o755); err != nil {
		t.Fatal(err)
	}
	s := &Server{alacritty: terminal, controlPath: filepath.Join(folder, "control.sock"), subs: map[int]chan Snapshot{}}
	s.ensureViewer()
	if !s.viewerVisible() {
		t.Fatal("the window is not visible after it was opened")
	}
	for deadline := time.Now().Add(10 * time.Second); s.viewerVisible(); time.Sleep(20 * time.Millisecond) {
		if time.Now().After(deadline) {
			t.Fatal("the window still counts as visible after it was closed")
		}
	}
}

func TestTheScreenGetsTheNewestSnapshot(t *testing.T) {
	const count = 200000
	updates, done := make(chan Snapshot, 1), make(chan struct{})
	go func() {
		defer close(done)
		for snap := range updates {
			if snap.Status == "last" {
				return
			}
		}
	}()
	go func() {
		for range count {
			keepLatest(updates, Snapshot{Status: "earlier"})
		}
		keepLatest(updates, Snapshot{Status: "last"})
	}()
	select {
	case <-done:
	case <-time.After(20 * time.Second):
		t.Fatal("the screen gets no more updates")
	}
}

func TestASlowWindowGetsTheNewestSnapshot(t *testing.T) {
	s := &Server{subs: map[int]chan Snapshot{}}
	slow, _ := s.addSubscriber()
	var all sync.WaitGroup
	for range 50 {
		all.Go(func() {
			s.mu.Lock()
			s.queue = append(s.queue, "phrase")
			s.mu.Unlock()
			s.broadcast()
		})
	}
	all.Wait()
	var last Snapshot
	for len(slow) > 0 {
		last = <-slow
	}
	if len(last.Queue) != 50 {
		t.Fatalf("the window ends with %d of 50 phrases", len(last.Queue))
	}
}

func TestAnAgentThatEndsLateSaysNothingAboutTheNext(t *testing.T) {
	folder := t.TempDir()
	started := filepath.Join(folder, "started")
	// It leaves a program behind that holds its output, so its end is only noticed after a while.
	script := `echo >> "$0"; sleep 4 & read -r _; echo '{"id":1,"result":{}}'; read -r _; echo '{"id":2,"result":{"sessionId":"s"}}'; cat > /dev/null`
	s := &Server{agentArgv: []string{"sh", "-c", script, started}, agentCwd: folder, subs: map[int]chan Snapshot{}}
	defer s.shutdown()
	for range 2 {
		s.clearContext()
		if err := s.ensureAgent(); err != nil {
			t.Fatal(err)
		}
	}
	time.Sleep(3 * time.Second)
	if err := s.ensureAgent(); err != nil {
		t.Fatal(err)
	}
	if lines, _ := os.ReadFile(started); len(lines) != 2 {
		t.Fatalf("started %d agents, want 2", len(lines))
	}
}

func TestPunctuationAloneGoesToTheOtherRoute(t *testing.T) {
	folder := t.TempDir()
	handled := make(chan string, 1)
	slowRoute(t, filepath.Join(folder, "fallback.sock"), handled)
	s := &Server{alacritty: "none", controlPath: filepath.Join(folder, "control.sock"), fallbackPath: filepath.Join(folder, "fallback.sock"), subs: map[int]chan Snapshot{}}
	s.handleText("...", `{"label":"speech","text":"..."}`)
	select {
	case text := <-handled:
		if text != "..." {
			t.Errorf("got %q", text)
		}
	case <-time.After(10 * time.Second):
		t.Error("nothing arrived")
	}
}

func TestOnlyOurViewerIsAskedToEnd(t *testing.T) {
	var groups []int
	kill = func(pid int, _ syscall.Signal) error { groups = append(groups, pid); return nil }
	defer func() { kill = syscall.Kill }()
	s := &Server{controlPath: "/run/control.sock"}
	for _, pid := range []int{1, 0, -1, -4000, os.Getpid(), syscall.Getpgrp()} {
		s.terminate(pid)
	}
	for _, c := range []struct {
		arguments []string
		ours      bool
	}{
		{[]string{"--viewer", "--control-socket", "/run/control.sock"}, true},
		{[]string{"--viewer", "--control-socket", "/run/control.sock.old"}, false},
		{[]string{"tail", "-f", "/run/control.sock"}, false},
	} {
		groups = nil
		window := exec.Command("sh", append([]string{"-c", "read line", "alacritty"}, c.arguments...)...)
		input, _ := window.StdinPipe()
		if err := window.Start(); err != nil {
			t.Fatal(err)
		}
		s.terminate(window.Process.Pid)
		if asked := slices.Equal(groups, []int{-window.Process.Pid}); asked != c.ours || !asked && groups != nil {
			t.Errorf("%v: signalled the groups %v", c.arguments, groups)
		}
		input.Close() // One that was not asked to end now ends by itself.
		window.Wait()
		if window.ProcessState.Sys().(syscall.WaitStatus).Signaled() != c.ours {
			t.Errorf("%v: %v", c.arguments, window.ProcessState)
		}
	}
}
