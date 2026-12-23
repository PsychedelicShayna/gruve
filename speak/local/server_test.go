package main

import (
	"context"
	"path/filepath"
	"testing"
)

func TestTextThatLooksLikeACommandIsSpoken(t *testing.T) {
	path := filepath.Join(t.TempDir(), "voice.sock")
	listener, err := openUnixSocket(path)
	if err != nil {
		t.Fatal(err)
	}
	defer listener.Close()
	daemon := &Daemon{rootCtx: context.Background(), currentVoice: "bella", queue: make(chan SpeakRequest, 2)}
	voice := "bella"
	go func() {
		for {
			conn, err := listener.Accept()
			if err != nil {
				return
			}
			handleVoiceConn(conn, daemon, voice)
		}
	}()
	for _, text := range []string{"/clear", "/etc/hosts names other computers."} {
		if err := speakText(path, text); err != nil {
			t.Fatal(err)
		}
		if request := <-daemon.queue; request.Text != text {
			t.Fatalf("queued %q, want %q", request.Text, text)
		}
	}
	daemon.voiceMu.Lock()
	daemon.currentVoice = "sarah"
	daemon.voiceMu.Unlock()
	if err := speakText(path, "Too late."); err == nil {
		t.Fatal("a request that the service refused counts as spoken")
	}
}
