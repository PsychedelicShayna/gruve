package main

import (
	"bufio"
	"bytes"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"strings"
	"syscall"
	"time"
	"unsafe"
)

// pipeSource owns one PulseAudio/PipeWire module-pipe-source instance and the
// write end of its FIFO. pactl is used for module management because the
// module must live inside pipewire-pulse, not in this process.
type pipeSource struct {
	module string
	fifo   string
	fd     int
	demand *sourceDemand
}

func pactl(args ...string) (string, error) {
	out, err := exec.Command("pactl", args...).CombinedOutput()
	if err != nil {
		return "", fmt.Errorf("pactl %s: %w: %s", strings.Join(args, " "), err, bytes.TrimSpace(out))
	}
	return strings.TrimSpace(string(out)), nil
}

// unloadStale removes any module-pipe-source left over from a previous run
// that references our FIFO, so a crash does not leave two sources behind.
func unloadStale(fifo string) error {
	out, err := pactl("list", "modules", "short")
	if err != nil {
		return err
	}
	sc := bufio.NewScanner(strings.NewReader(out))
	for sc.Scan() {
		fields := strings.Fields(sc.Text())
		if len(fields) < 2 || fields[1] != "module-pipe-source" {
			continue
		}
		if !strings.Contains(sc.Text(), "file="+fifo) {
			continue
		}
		if _, err := pactl("unload-module", fields[0]); err != nil {
			return err
		}
		logf("unloaded stale module %s", fields[0])
	}
	return nil
}

func openPipeSource(c *config) (*pipeSource, error) {
	if err := unloadStale(c.Fifo); err != nil {
		return nil, err
	}
	_ = os.Remove(c.Fifo) // the module creates it; a leftover regular file would break it
	id, err := pactl("load-module", "module-pipe-source",
		"source_name="+c.SourceName,
		"file="+c.Fifo,
		"format=s16le",
		fmt.Sprintf("rate=%d", c.Rate),
		fmt.Sprintf("channels=%d", c.Channels),
		// Outer quotes keep the value one module argument; inner quotes survive
		// into the property parser (verified against PipeWire 1.6.8).
		fmt.Sprintf("source_properties=\"node.description='%s'\"", c.Description),
	)
	if err != nil {
		return nil, err
	}
	p := &pipeSource{module: id, fifo: c.Fifo, fd: -1}
	fd, err := openWriter(c.Fifo)
	if err != nil {
		p.close()
		return nil, err
	}
	p.fd = fd
	p.demand, err = openSourceDemand(c.SourceName)
	if err != nil {
		p.close()
		return nil, err
	}
	return p, nil
}

// openWriter opens our end of the FIFO. The module opens the read end; ours is
// non-blocking so writes never stall the receive loop. ENXIO means the reader
// is not there yet, so it retries for up to five seconds.
func openWriter(fifo string) (int, error) {
	deadline := time.Now().Add(5 * time.Second)
	for {
		fd, err := syscall.Open(fifo, syscall.O_WRONLY|syscall.O_NONBLOCK|syscall.O_CLOEXEC, 0)
		if err == nil {
			return fd, nil
		}
		if !errors.Is(err, syscall.ENXIO) && !errors.Is(err, syscall.ENOENT) || time.Now().After(deadline) {
			return -1, fmt.Errorf("open %s for writing: %w", fifo, err)
		}
		time.Sleep(50 * time.Millisecond)
	}
}

// reopen replaces our write end after the module's reader went away (EPIPE).
// PipeWire closes and reopens the read end when the node is re-created, and
// the module keeps the same source, so clients stay connected.
func (p *pipeSource) reopen() error {
	if p.fd >= 0 {
		syscall.Close(p.fd)
		p.fd = -1
	}
	fd, err := openWriter(p.fifo)
	if err != nil {
		return err
	}
	p.fd = fd
	return nil
}

// FIONREAD on a pipe counts bytes in the pipe from either end (fs/pipe.c).
const fionread = 0x541B

// buffered reports how many bytes sit in the FIFO unread by the module.
func (p *pipeSource) buffered() (int, error) {
	var n int32
	_, _, e := syscall.Syscall(syscall.SYS_IOCTL, uintptr(p.fd), fionread, uintptr(unsafe.Pointer(&n)))
	if e != 0 {
		return 0, e
	}
	return int(n), nil
}

// write pushes one PCM frame; a full pipe reports false instead of blocking.
func (p *pipeSource) write(b []byte) (bool, error) {
	for len(b) > 0 {
		n, err := syscall.Write(p.fd, b)
		if errors.Is(err, syscall.EAGAIN) {
			return false, nil
		}
		if errors.Is(err, syscall.EINTR) {
			continue
		}
		if err != nil {
			return false, err
		}
		b = b[n:]
	}
	return true, nil
}

// hasDemand treats the bare FIFO sources used by private FIFO tests as demanded:
// they have no PipeWire module whose node state could be observed. A live source
// must always have a monitor; this is not a fallback for monitoring failures.
func (p *pipeSource) hasDemand() (bool, error) {
	if p.demand != nil {
		return p.demand.hasDemand()
	}
	if p.module != "" {
		return false, errSourceDemandUninitialized
	}
	return true, nil
}

func (p *pipeSource) close() {
	if p.demand != nil {
		p.demand.close()
	}
	if p.fd >= 0 {
		syscall.Close(p.fd)
		p.fd = -1
	}
	if p.module != "" {
		if _, err := pactl("unload-module", p.module); err != nil {
			logf("unload: %v", err)
		}
		p.module = ""
	}
}
