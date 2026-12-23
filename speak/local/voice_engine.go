// voice_engine.go — Lifecycle and streaming protocols for resident speech engines.

package main

import (
	"bufio"
	"bytes"
	"context"
	"encoding/binary"
	"errors"
	"fmt"
	"io"
	"log"
	"math"
	"os"
	"os/exec"
	"strconv"
	"strings"
	"sync"
	"time"
)

// VoiceEngine feeds one line at a time over stdin. Kokoro signals completion
// on stderr; Phonon interleaves PCM and line boundaries on a single pipe.
type VoiceEngine struct {
	name  string
	cfg   Config
	voice VoiceConfig

	mu     sync.Mutex
	cmd    *exec.Cmd
	stdin  io.WriteCloser
	cancel context.CancelFunc
	wait   chan struct{}

	pcm  chan []byte
	done chan struct{}

	phononFrames chan []byte // Per process; nil frame marks the end of a line.
}

// skipWAVHeader scans byte-by-byte through a WAV header looking
// for the "data" chunk marker, then reads and discards the 4-byte
// chunk size that follows it. After this call, the reader is
// positioned at the start of raw PCM sample data.
func skipWAVHeader(r *bufio.Reader) error {
	var seen bytes.Buffer

	window := make([]byte, 0, 4)

	for {
		b, err := r.ReadByte()
		if err != nil {
			return err
		}

		seen.WriteByte(b)

		// Sliding 4-byte window to detect the "data" marker.
		window = append(window, b)
		if len(window) > 4 {
			window = window[1:]
		}

		if string(window) == "data" {
			// Skip the 4-byte data chunk size field.
			size := make([]byte, 4)
			if _, err := io.ReadFull(r, size); err != nil {
				return err
			}
			return nil
		}

		if seen.Len() > 4096 {
			return fmt.Errorf(
				"did not find WAV data chunk in first %d bytes",
				seen.Len(),
			)
		}
	}
}

// readStderr watches koko's stderr for the "Audio written to
// stdout" sentinel that signals a line of text has been fully
// synthesized. Informational lines are silently dropped;
// anything else is logged.
func (self *VoiceEngine) readStderr(ctx context.Context, stderr io.Reader, ready chan<- struct{}) {
	scanner := bufio.NewScanner(stderr)

	for scanner.Scan() {
		line := scanner.Text()
		if strings.Contains(line, "Entering streaming mode") {
			select {
			case ready <- struct{}{}:
			default:
			}
			continue
		}

		// Sentinel: koko finished synthesizing one line of input.
		if strings.Contains(line, "Audio written to stdout") {
			select {
			case self.done <- struct{}{}:
			case <-ctx.Done():
				return
			}
			continue
		}

		// Swallow koko's startup/info noise.
		if strings.Contains(line, "Entering streaming mode") ||
			strings.Contains(line, "Voice styles loaded") ||
			strings.Contains(line, " INFO") ||
			strings.Contains(line, "\tINFO") {
			continue
		}

		log.Printf("voice %s: %s", self.name, line)
	}
}

// readPCM reads raw PCM audio from koko's stdout in 16KB chunks,
// skipping the initial WAV header. Each chunk is sent to
// self.pcm for the player.
func (self *VoiceEngine) readPCM(ctx context.Context, stdout io.Reader) {
	reader := bufio.NewReaderSize(stdout, 64*1024)

	if err := skipWAVHeader(reader); err != nil {
		if ctx.Err() == nil {
			log.Printf("voice %s: wav header read failed: %v", self.name, err)
		}
		return
	}

	buf := make([]byte, 16*1024)

	for {
		n, err := reader.Read(buf)

		if n > 0 {
			chunk := make([]byte, n)
			copy(chunk, buf[:n])

			select {
			case self.pcm <- chunk:
			case <-ctx.Done():
				return
			}
		}

		if err != nil {
			if !errors.Is(err, io.EOF) && ctx.Err() == nil {
				log.Printf("voice %s: pcm read failed: %v", self.name, err)
			}
			return
		}
	}
}

// readPhonon keeps the handshake and all subsequent frames on the same
// buffered reader so bytes read ahead during startup are never discarded.
func readPhonon(ctx context.Context, stdout io.Reader, ready chan<- struct{}, frames chan<- []byte) {
	defer close(frames)
	reader := bufio.NewReader(stdout)
	var greeting [6]byte
	if _, err := io.ReadFull(reader, greeting[:]); err != nil || string(greeting[:]) != "READY\n" {
		return
	}
	select {
	case ready <- struct{}{}:
	case <-ctx.Done():
		return
	}

	var header [4]byte
	for {
		if _, err := io.ReadFull(reader, header[:]); err != nil {
			return
		}
		size := binary.LittleEndian.Uint32(header[:])
		if size > 16*1024 || size%4 != 0 {
			return
		}
		var pcm []byte
		if size != 0 {
			pcm = make([]byte, size)
			if _, err := io.ReadFull(reader, pcm); err != nil {
				return
			}
		}
		select {
		case frames <- pcm:
		case <-ctx.Done():
			return
		}
	}
}

// clearStaleSignals discards any leftover pcm chunks and done
// signals from a previous koko run so they don't bleed into
// the next synthesis.
func (self *VoiceEngine) clearStaleSignals() {
	for {
		select {
		case <-self.pcm:
		case <-self.done:
		default:
			return
		}
	}
}

// WriteLines feeds each non-empty line to the resident engine.
func (self *VoiceEngine) WriteLines(lines []string) error {
	self.mu.Lock()
	stdin := self.stdin
	self.mu.Unlock()

	if stdin == nil {
		return errors.New("voice engine stdin is not available")
	}

	for _, line := range lines {
		if strings.TrimSpace(line) == "" {
			continue
		}

		if _, err := io.WriteString(stdin, line+"\n"); err != nil {
			return err
		}
	}

	return nil
}

// stopLocked cancels the subprocess context, sends SIGINT, and
// waits up to 400ms for a clean exit before escalating to
// SIGKILL. Must be called with self.mu held.
func (self *VoiceEngine) stopLocked() {
	if self.cancel != nil {
		self.cancel()
	}

	if self.cmd != nil && self.cmd.Process != nil {
		_ = self.cmd.Process.Signal(os.Interrupt)

		wait := self.wait
		timer := time.NewTimer(400 * time.Millisecond)

		select {
		case <-wait:
			timer.Stop()
		case <-timer.C:
			if self.cmd != nil && self.cmd.Process != nil {
				_ = self.cmd.Process.Kill()
			}
			if wait != nil {
				<-wait
			}
		}
	}

	self.cmd = nil
	self.stdin = nil
	self.cancel = nil
	self.wait = nil
	self.phononFrames = nil
}

// applyVoiceParameters validates overrides before an existing engine is stopped.
func applyVoiceParameters(voice VoiceConfig, settings []string) (VoiceConfig, error) {
	if voice.Style == phononStyle && len(settings) != 0 {
		return voice, fmt.Errorf("Phonon does not support voice parameters")
	}
	for _, setting := range settings {
		key, value, found := strings.Cut(setting, "=")
		if !found {
			return VoiceConfig{}, fmt.Errorf("expected key=value, got %q", setting)
		}
		switch key {
		case "speed":
			speed, err := strconv.ParseFloat(value, 64)
			if err != nil || math.IsNaN(speed) || math.IsInf(speed, 0) || speed < 0.5 || speed > 2 {
				return VoiceConfig{}, fmt.Errorf("speed must be a finite number from 0.5 to 2.0")
			}
			voice.Speed = speed
		case "initial_silence":
			tokens, err := strconv.Atoi(value)
			if err != nil || tokens < 0 || tokens > 100 {
				return VoiceConfig{}, fmt.Errorf("initial_silence must be an integer from 0 to 100 tokens")
			}
			voice.InitialSilence = tokens
		default:
			return VoiceConfig{}, fmt.Errorf("unknown voice parameter %q", key)
		}
	}
	return voice, nil
}

func (voice VoiceConfig) validatePlayer(player PlayerConfig) error {
	if voice.Style == phononStyle && (player.AudioRate != 24000 || player.AudioChannels != 1 || player.AudioFormat != "floatle") {
		return errors.New("Phonon requires mono floatle audio at 24000 Hz")
	}
	return nil
}

func (self *VoiceEngine) command(ctx context.Context) (*exec.Cmd, error) {
	if self.voice.Style == phononStyle {
		if err := self.voice.validatePlayer(self.cfg.Player); err != nil {
			return nil, err
		}
		helper, model, err := phononPaths()
		if err != nil {
			return nil, err
		}
		return exec.CommandContext(ctx, helper, model), nil
	}

	language, found := findVoiceLanguage(self.voice.Style)
	if !found {
		return nil, fmt.Errorf("unsupported voice language for %q", self.voice.Style)
	}

	args := []string{
		"--lan", language.Code,
		"--model", self.cfg.Kokoro.Model,
		"--data", self.cfg.Kokoro.Data,
		"--style", self.voice.Style,
		"--speed", strconv.FormatFloat(self.voice.Speed, 'f', -1, 64),
		"--initial-silence", strconv.Itoa(self.voice.InitialSilence),
		"stream",
	}

	cmd := exec.CommandContext(ctx, self.cfg.Kokoro.Binary, args...)
	cmd.Dir = self.cfg.Kokoro.Root
	return cmd, nil
}

func (self *VoiceEngine) startLocked(rootCtx, startupCtx context.Context) error {
	if err := startupCtx.Err(); err != nil {
		return err
	}
	procCtx, cancel := context.WithCancel(rootCtx)
	cmd, err := self.command(procCtx)
	if err != nil {
		cancel()
		return err
	}

	stdin, err := cmd.StdinPipe()
	if err != nil {
		cancel()
		return err
	}

	stdout, err := cmd.StdoutPipe()
	if err != nil {
		cancel()
		return err
	}

	phonon := self.voice.Style == phononStyle
	var stderr io.ReadCloser
	if phonon {
		// The helper reports only fixed messages, never the spoken text.
		cmd.Stderr = os.Stderr
	} else {
		stderr, err = cmd.StderrPipe()
		if err != nil {
			cancel()
			return err
		}
	}

	if err := cmd.Start(); err != nil {
		cancel()
		return err
	}

	self.cmd = cmd
	self.stdin = stdin
	self.cancel = cancel
	wait := make(chan struct{})
	ready := make(chan struct{}, 1)
	self.wait = wait

	var frames chan []byte
	if phonon {
		frames = make(chan []byte, 64)
		self.phononFrames = frames
	} else {
		go self.readPCM(procCtx, stdout)
		go self.readStderr(procCtx, stderr, ready)
	}

	// Keep the Phonon reader bound to this process, never a replacement.
	go func() {
		died := false
		if phonon {
			// Interrupt ReadFull as well as blocked frame sends on shutdown.
			stopClose := context.AfterFunc(procCtx, func() { _ = stdout.Close() })
			readPhonon(procCtx, stdout, ready, frames)
			stopClose()
			died = procCtx.Err() == nil
			// A bad frame may leave a live helper waiting for more input.
			cancel()
		}
		err := cmd.Wait()
		close(wait)

		if err != nil && (died || procCtx.Err() == nil) {
			log.Printf("voice %s: %s exited: %v", self.name, cmd.Args[0], err)
		}

		self.mu.Lock()
		if self.cmd == cmd {
			self.cmd = nil
			self.stdin = nil
			self.cancel = nil
			self.wait = nil
			self.phononFrames = nil
		}
		self.mu.Unlock()
	}()

	timer := time.NewTimer(30 * time.Second)
	defer timer.Stop()
	select {
	case <-ready:
		return nil
	case <-wait:
		return fmt.Errorf("%s exited before becoming ready", cmd.Args[0])
	case <-startupCtx.Done():
		self.stopLocked()
		return startupCtx.Err()
	case <-timer.C:
		self.stopLocked()
		return fmt.Errorf("%s startup timed out", cmd.Args[0])
	}
}

func NewVoiceEngine(name string, cfg Config, voice VoiceConfig) *VoiceEngine {
	return &VoiceEngine{
		name:  name,
		cfg:   cfg,
		voice: voice,
		pcm:   make(chan []byte, 64),
		done:  make(chan struct{}, 64),
	}
}

// Ensure lets an interrupted utterance abandon startup without tying an
// already-ready resident process to the lifetime of that utterance.
func (self *VoiceEngine) Ensure(rootCtx, startupCtx context.Context) error {
	self.mu.Lock()
	defer self.mu.Unlock()

	if self.cmd != nil && self.cmd.Process != nil {
		return nil
	}

	return self.startLocked(rootCtx, startupCtx)
}

// Restart kills the running subprocess (if any), drains
// leftover signals from previous runs, and starts a fresh one.
func (self *VoiceEngine) Restart(ctx context.Context) error {
	self.mu.Lock()
	defer self.mu.Unlock()

	self.stopLocked()
	self.clearStaleSignals()

	return self.startLocked(ctx, ctx)
}

func (self *VoiceEngine) Stop() {
	self.mu.Lock()
	defer self.mu.Unlock()

	self.stopLocked()
	self.clearStaleSignals()
}
