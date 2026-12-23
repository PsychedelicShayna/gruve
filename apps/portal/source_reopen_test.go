package main

import (
	"errors"
	"path/filepath"
	"syscall"
	"testing"
)

// PipeWire closes and reopens the read end of the FIFO when it re-creates the
// source node. The writer must survive that instead of stopping audio for good.
func TestPipeSourceReopensAfterReaderRestart(t *testing.T) {
	fifo := filepath.Join(t.TempDir(), "src.fifo")
	if err := syscall.Mkfifo(fifo, 0o600); err != nil {
		t.Fatal(err)
	}
	openReader := func() int {
		fd, err := syscall.Open(fifo, syscall.O_RDONLY|syscall.O_NONBLOCK|syscall.O_CLOEXEC, 0)
		if err != nil {
			t.Fatal(err)
		}
		return fd
	}
	reader := openReader()
	fd, err := openWriter(fifo)
	if err != nil {
		t.Fatal(err)
	}
	p := &pipeSource{fifo: fifo, fd: fd}
	defer p.close()
	frame := []byte{1, 2, 3, 4}
	if ok, err := p.write(frame); !ok || err != nil {
		t.Fatalf("first write: ok=%v err=%v", ok, err)
	}
	got := make([]byte, 8)
	if n, err := syscall.Read(reader, got); err != nil || n != len(frame) {
		t.Fatalf("first read: %d bytes, err %v", n, err)
	}

	syscall.Close(reader)
	if _, err := p.write(frame); !errors.Is(err, syscall.EPIPE) {
		t.Fatalf("write without a reader: got %v, want EPIPE", err)
	}

	reader = openReader()
	defer syscall.Close(reader)
	if err := p.reopen(); err != nil {
		t.Fatalf("reopen: %v", err)
	}
	if ok, err := p.write(frame); !ok || err != nil {
		t.Fatalf("write after reopen: ok=%v err=%v", ok, err)
	}
	n, err := syscall.Read(reader, got)
	if err != nil || n != len(frame) {
		t.Fatalf("reader got %d bytes, err %v; want %d", n, err, len(frame))
	}
}
