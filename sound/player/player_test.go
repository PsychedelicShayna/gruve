package player

import (
	"context"
	"errors"
	"io"
	"os"
	"testing"
	"time"
)

// A paused player leaves the FIFO full. Cancelling must still end the write.
func TestWritePCMCancelsWhileFull(t *testing.T) {
	sink, writer, err := os.Pipe()
	if err != nil {
		t.Fatal(err)
	}
	defer sink.Close()
	defer writer.Close()
	player := OnPipe(writer, Format{Encoding: "floatle", Rate: 24000, Channels: 1})
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	result := make(chan error, 1)
	go func() { result <- player.WritePCM(ctx, make([]byte, 1<<20)) }()
	select {
	case err := <-result:
		t.Fatalf("write finished without a reader: %v", err)
	case <-time.After(100 * time.Millisecond):
	}
	cancel()
	select {
	case err := <-result:
		if !errors.Is(err, context.Canceled) {
			t.Fatalf("cancelled write = %v", err)
		}
	case <-time.After(2 * time.Second):
		t.Fatal("cancelled write is still blocked")
	}
	go io.Copy(io.Discard, sink)
	if err := player.WritePCM(context.Background(), make([]byte, 1<<20)); err != nil {
		t.Fatalf("write after cancellation: %v", err)
	}
}

func TestPlayingUntilTheWrittenSoundIsOver(t *testing.T) {
	sink, writer, err := os.Pipe()
	if err != nil {
		t.Fatal(err)
	}
	defer sink.Close()
	defer writer.Close()
	go io.Copy(io.Discard, sink)
	const second = 24000 * 4
	player := OnPipe(writer, Format{Encoding: "floatle", Rate: 24000, Channels: 1})
	if player.Playing() {
		t.Fatal("playing before anything was written")
	}
	began := time.Now()
	for range 2 {
		if err := player.WritePCM(context.Background(), make([]byte, second/5)); err != nil {
			t.Fatal(err)
		}
	}
	for player.Playing() {
		time.Sleep(5 * time.Millisecond)
	}
	if took := time.Since(began); took < 400*time.Millisecond || took > 2*time.Second {
		t.Fatalf("0.4 s of sound took %v", took)
	}
	if err := player.WritePCM(context.Background(), make([]byte, second/2)); err != nil {
		t.Fatal(err)
	}
	player.Stop()
	if player.Playing() {
		t.Fatal("playing after it was stopped")
	}
}
