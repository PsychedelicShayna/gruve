// Package player plays raw PCM audio as it arrives. It drives a libmpv
// instance that reads from a Unix FIFO; callers write PCM data to the
// FIFO. Linux-only due to cgo libmpv bindings.
package player

/*
#cgo pkg-config: mpv
#include <stdlib.h>
#include <mpv/client.h>
*/
import "C"

import (
	"context"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"syscall"
	"time"
	"unsafe"
)

// Format describes the PCM data that will be written.
type Format struct {
	Encoding string // As mpv's demuxer-rawaudio-format calls it, such as "floatle".
	Rate     int
	Channels int
}

type Player struct {
	handle   *C.mpv_handle
	fifoPath string
	fifo     *os.File
}

func mpvErrorString(code C.int) string {
	return C.GoString(C.mpv_error_string(code))
}

func (self *Player) setOption(name, value string) error {
	cname := C.CString(name)
	cvalue := C.CString(value)
	defer C.free(unsafe.Pointer(cname))
	defer C.free(unsafe.Pointer(cvalue))

	if code := C.mpv_set_option_string(self.handle, cname, cvalue); code < 0 {
		return errors.New(mpvErrorString(code))
	}

	return nil
}

func (self *Player) command(args ...string) error {
	cargs := make([]*C.char, len(args)+1)

	for i, arg := range args {
		cargs[i] = C.CString(arg)
		defer C.free(unsafe.Pointer(cargs[i]))
	}

	argPtr := (**C.char)(unsafe.Pointer(&cargs[0]))

	if code := C.mpv_command(self.handle, argPtr); code < 0 {
		return errors.New(mpvErrorString(code))
	}

	return nil
}

// resetPlayerFIFO tears down any existing FIFO and creates a
// fresh one in non-blocking mode so writes don't block when MPV
// hasn't started reading.
func (self *Player) resetPlayerFIFO() error {
	if self.fifo != nil {
		_ = self.fifo.Close()
		self.fifo = nil
	}

	_ = os.Remove(self.fifoPath)

	mkErr := syscall.Mkfifo(self.fifoPath, 0600)
	if mkErr != nil && !errors.Is(mkErr, os.ErrExist) {
		return fmt.Errorf("create player fifo: %w", mkErr)
	}

	fifo, err := os.OpenFile(self.fifoPath, os.O_RDWR, 0600)
	if err != nil {
		return fmt.Errorf("open player fifo: %w", err)
	}

	if err := syscall.SetNonblock(int(fifo.Fd()), true); err != nil {
		_ = fifo.Close()
		return fmt.Errorf("set player fifo nonblock: %w", err)
	}

	self.fifo = fifo
	return nil
}

func (self *Player) loadFIFO() error {
	return self.command("loadfile", self.fifoPath, "replace")
}

// WritePCM writes raw PCM data to the FIFO for MPV to play.
// Retries on EAGAIN (non-blocking FIFO full) with a short sleep.
//
// Go may instead wait inside Write until the FIFO has room, so cancelling
// ctx also expires the write deadline. Otherwise /stop would wait for MPV.
func (self *Player) WritePCM(ctx context.Context, data []byte) error {
	fifo := self.fifo

	if err := fifo.SetWriteDeadline(time.Time{}); err != nil {
		return err
	}

	stopInterrupt := context.AfterFunc(ctx, func() {
		_ = fifo.SetWriteDeadline(time.Unix(1, 0))
	})
	defer stopInterrupt()

	for len(data) > 0 {
		select {
		case <-ctx.Done():
			return ctx.Err()
		default:
		}

		n, err := fifo.Write(data)

		if n > 0 {
			data = data[n:]
			continue
		}

		if err == nil {
			continue
		}

		if errors.Is(err, syscall.EAGAIN) {
			time.Sleep(5 * time.Millisecond)
			continue
		}

		if ctx.Err() != nil {
			return ctx.Err()
		}

		return err
	}

	return nil
}

func (self *Player) Close() {
	if self == nil {
		return
	}

	if self.fifo != nil {
		_ = self.fifo.Close()
		self.fifo = nil
	}

	if self.fifoPath != "" {
		_ = os.Remove(self.fifoPath)
	}

	if self.handle != nil {
		C.mpv_terminate_destroy(self.handle)
		self.handle = nil
	}
}

// Stop interrupts MPV playback and recreates the FIFO so it's
// ready for the next utterance.
func (self *Player) Stop() {
	if self == nil || self.handle == nil {
		return
	}

	_ = self.command("stop")
	_ = self.resetPlayerFIFO()
	_ = self.loadFIFO()
}

// OnPipe makes a player that only writes to pipe, without mpv and without
// sound, so that tests can read what would be played.
func OnPipe(pipe *os.File) *Player {
	return &Player{fifo: pipe}
}

// Open starts a silent player. Its FIFO is kept in dir.
func Open(dir string, format Format) (*Player, error) {
	if err := os.MkdirAll(dir, 0700); err != nil {
		return nil, err
	}

	player := &Player{
		handle:   C.mpv_create(),
		fifoPath: filepath.Join(dir, "player.raw"),
	}

	if player.handle == nil {
		return nil, errors.New("mpv_create returned nil")
	}

	options := map[string]string{
		"terminal":                "no",
		"video":                   "no",
		"force-window":            "no",
		"idle":                    "yes",
		"cache":                   "no",
		"demuxer-cache-wait":      "no",
		"demuxer":                 "rawaudio",
		"demuxer-rawaudio-format": format.Encoding,
		"demuxer-rawaudio-rate": fmt.Sprintf(
			"%d", format.Rate,
		),
		"demuxer-rawaudio-channels": fmt.Sprintf(
			"%d", format.Channels,
		),
		"audio-display":      "no",
		"really-quiet":       "yes",
		"msg-level":          "all=no",
		"gapless-audio":      "yes",
		"initial-audio-sync": "no",
		"audio-buffer":       "0.05",
		"untimed":            "no",
	}

	for name, value := range options {
		if err := player.setOption(name, value); err != nil {
			player.Close()
			return nil, fmt.Errorf(
				"mpv option %s=%s: %w",
				name, value, err,
			)
		}
	}

	if code := C.mpv_initialize(player.handle); code < 0 {
		player.Close()
		return nil, fmt.Errorf(
			"mpv initialize: %s",
			mpvErrorString(code),
		)
	}

	if err := player.resetPlayerFIFO(); err != nil {
		player.Close()
		return nil, err
	}

	if err := player.loadFIFO(); err != nil {
		player.Close()
		return nil, err
	}

	return player, nil
}
