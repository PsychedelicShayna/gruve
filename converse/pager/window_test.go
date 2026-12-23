package main

import (
	"os"
	"path/filepath"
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
