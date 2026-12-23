// daemon.go — Daemon owns one resident voice engine and listener, a shared
// playback queue, and an MPV player. Voice changes invalidate queued requests,
// cancel playback, and release the old process before starting its replacement.

package main

import (
	"context"
	"errors"
	"fmt"
	"log"
	"net"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	audio "github.com/PsychedelicShayna/gruve/sound/player"
)

type SpeakRequest struct {
	ID    uint64
	Epoch uint64
	Voice string
	Text  string
}

type Daemon struct {
	cfg      Config
	player   *audio.Player
	engine   *VoiceEngine
	listener net.Listener
	voiceMu  sync.Mutex
	queue    chan SpeakRequest
	nextID   atomic.Uint64
	epoch    atomic.Uint64
	rootCtx  context.Context

	// Serialize registration with /stop, which preserves queued requests
	// and therefore cannot rely on an epoch change to interrupt a start.
	startMu      sync.Mutex
	playMu       sync.Mutex
	currentMu    sync.Mutex
	currentVoice string
	currentStop  context.CancelFunc
	speaking     bool
}

// restartTimer safely stops and resets a timer, draining its
// channel first to avoid stale fires.
func restartTimer(t *time.Timer, dur time.Duration) {
	if !t.Stop() {
		select {
		case <-t.C:
		default:
		}
	}
	t.Reset(dur)
}

func NewDaemon(ctx context.Context, cfg Config) (*Daemon, error) {
	player, err := audio.Open(cfg.Daemon.RuntimeDir, audio.Format{
		Encoding: cfg.Player.AudioFormat,
		Rate:     cfg.Player.AudioRate,
		Channels: cfg.Player.AudioChannels,
	})
	if err != nil {
		return nil, err
	}

	self := &Daemon{
		cfg:     cfg,
		player:  player,
		queue:   make(chan SpeakRequest, 256),
		rootCtx: ctx,
	}

	if len(listSelectableVoices(cfg)) == 0 {
		player.Close()
		return nil, errors.New("no selectable voices")
	}

	return self, nil
}

func (self *Daemon) Close() {
	self.voiceMu.Lock()
	defer self.voiceMu.Unlock()
	self.cancelPlayback(true)
	self.playMu.Lock()
	defer self.playMu.Unlock()
	self.removeResidentVoice()
	_ = os.Remove(filepath.Join(self.cfg.Daemon.SocketDir, "active.sock"))

	if self.player != nil {
		self.player.Close()
	}
}

// removeResidentVoice waits for the engine to exit before unlinking its listener.
// Caller holds voiceMu and playMu.
func (self *Daemon) removeResidentVoice() {
	if self.engine != nil {
		self.engine.Stop()
		self.engine = nil
	}
	if self.listener != nil {
		_ = self.listener.Close()
		self.listener = nil
	}
	self.currentMu.Lock()
	name := self.currentVoice
	self.currentVoice = ""
	self.currentMu.Unlock()
	if name != "" {
		_ = os.Remove(voiceSocketPath(self.cfg, name))
	}
}

// startResidentVoice publishes the socket only after the engine is ready.
// Caller holds voiceMu and playMu.
func (self *Daemon) startResidentVoice(name string, voice VoiceConfig) error {
	engine := NewVoiceEngine(name, self.cfg, voice)
	if err := engine.Ensure(self.rootCtx, self.rootCtx); err != nil {
		engine.Stop()
		return err
	}
	socketPath := voiceSocketPath(self.cfg, name)
	listener, err := openUnixSocket(socketPath)
	if err != nil {
		engine.Stop()
		return err
	}
	activePath := filepath.Join(self.cfg.Daemon.SocketDir, "active.sock")
	temporary := activePath + ".tmp"
	_ = os.Remove(temporary)
	if err = os.Symlink(socketPath, temporary); err == nil {
		err = os.Rename(temporary, activePath)
	}
	if err != nil {
		_ = listener.Close()
		_ = os.Remove(socketPath)
		_ = os.Remove(temporary)
		engine.Stop()
		return err
	}
	self.engine = engine
	self.listener = listener
	self.currentMu.Lock()
	self.currentVoice = name
	self.currentMu.Unlock()
	go runAcceptLoop(self.rootCtx, listener, func(conn net.Conn) {
		handleVoiceConn(conn, self, name)
	})
	return nil
}

func (self *Daemon) UseVoice(name string, settings ...string) error {
	self.voiceMu.Lock()
	defer self.voiceMu.Unlock()

	if name == "" {
		return fmt.Errorf("voice name is required")
	}
	canonical, err := resolveVoice(self.cfg, name)
	if err != nil {
		return err
	}
	name = canonical
	requestedVoice, err := applyVoiceParameters(self.cfg.Voices[name], settings)
	if err != nil {
		return err
	}
	if err := requestedVoice.validatePlayer(self.cfg.Player); err != nil {
		return err
	}
	self.currentMu.Lock()
	previous := self.currentVoice
	self.currentMu.Unlock()
	if previous == name && self.engine != nil && self.engine.voice == requestedVoice {
		return nil
	}

	self.cancelPlayback(true)
	self.playMu.Lock()
	defer self.playMu.Unlock()
	self.player.Stop()
	var previousVoice VoiceConfig
	if self.engine != nil {
		previousVoice = self.engine.voice
	}
	self.removeResidentVoice()
	if err := self.startResidentVoice(name, requestedVoice); err != nil {
		if previous != "" {
			if restoreErr := self.startResidentVoice(previous, previousVoice); restoreErr != nil {
				return fmt.Errorf("start %s: %v; restore %s: %w", name, err, previous, restoreErr)
			}
		}
		return fmt.Errorf("start %s: %w", name, err)
	}
	return nil
}

func (self *Daemon) Enqueue(voiceName, text string) (SpeakRequest, error) {
	self.voiceMu.Lock()
	defer self.voiceMu.Unlock()
	if voiceName != self.currentVoice {
		return SpeakRequest{}, fmt.Errorf("voice %q is no longer resident", voiceName)
	}
	req := SpeakRequest{
		ID:    self.nextID.Add(1),
		Epoch: self.epoch.Load(),
		Voice: voiceName,
		Text:  text,
	}

	select {
	case self.queue <- req:
		return req, nil
	case <-self.rootCtx.Done():
		return SpeakRequest{}, self.rootCtx.Err()
	}
}

func (self *Daemon) Status() string {
	self.voiceMu.Lock()
	defer self.voiceMu.Unlock()
	self.currentMu.Lock()
	current := self.currentVoice
	// The next request may already be prepared while the last sentence is still heard.
	speaking := self.speaking || self.player.Playing()
	self.currentMu.Unlock()

	var b strings.Builder
	fmt.Fprintf(&b, "current_voice=%s\n", current)
	fmt.Fprintf(&b, "speaking=%t\n", speaking)
	if self.engine != nil {
		fmt.Fprintf(&b, "current_speed=%g\n", self.engine.voice.Speed)
		fmt.Fprintf(&b, "current_initial_silence=%d\n", self.engine.voice.InitialSilence)
		language, _ := findVoiceLanguage(self.engine.voice.Style)
		fmt.Fprintf(&b, "current_language=%s\n", language.Code)
	}
	fmt.Fprintf(&b, "epoch=%d\n", self.epoch.Load())
	fmt.Fprintf(&b, "queue_capacity=%d\n", cap(self.queue))
	fmt.Fprintf(&b, "queue_depth=%d\n", len(self.queue))

	for _, name := range listSelectableVoices(self.cfg) {
		fmt.Fprintf(&b, "voice.%s.selectable=true\n", name)
		if name == current {
			fmt.Fprintf(&b, "voice.%s.socket=%s\n", name, voiceSocketPath(self.cfg, name))
		}
	}

	return b.String()
}

// speak synthesizes and plays a single request. It feeds the
// text lines to the voice engine, then streams PCM chunks to
// MPV as they arrive. Only Kokoro requires a timed drain after completion;
// Phonon's line boundaries arrive in order on the audio stream.
func (self *Daemon) speak(req SpeakRequest) error {
	self.startMu.Lock()
	self.playMu.Lock()
	defer self.playMu.Unlock()

	ctx, cancel := context.WithCancel(self.rootCtx)
	self.currentMu.Lock()
	self.currentStop = cancel
	self.currentMu.Unlock()
	self.startMu.Unlock()

	defer func() {
		cancel()
		self.currentMu.Lock()
		self.speaking = false
		self.currentStop = nil
		self.currentMu.Unlock()
	}()

	if req.Epoch != self.epoch.Load() || req.Voice != self.currentVoice {
		return nil
	}
	voice := self.engine
	if voice == nil {
		return fmt.Errorf("no resident engine")
	}

	lines := prepareSpeechText(req.Text, self.cfg.Text)
	if len(lines) == 0 {
		return nil
	}

	self.currentMu.Lock()
	if req.Epoch != self.epoch.Load() || ctx.Err() != nil {
		self.currentMu.Unlock()
		return nil
	}
	self.speaking = true
	self.currentMu.Unlock()

	if err := voice.Ensure(self.rootCtx, ctx); err != nil {
		return err
	}
	if err := ctx.Err(); err != nil {
		return err
	}
	if voice.voice.Style == phononStyle {
		return self.speakPhonon(ctx, voice, lines)
	}

	if err := voice.WriteLines(lines); err != nil {
		if ctx.Err() == nil {
			_ = voice.Restart(self.rootCtx)
		}
		return err
	}

	expected := len(lines)
	done := 0
	drainDur := time.Duration(self.cfg.Text.DrainMs) * time.Millisecond

	// Pre-create the drain timer in a stopped state so we can
	// reset it later once all lines have been synthesized.
	drain := time.NewTimer(drainDur)
	if !drain.Stop() {
		<-drain.C
	}
	draining := false
	bytesWritten := 0

	for {
		// Drain phase: all expected "done" signals received.
		// Keep flushing any remaining PCM until DrainMs passes
		// with nothing new.
		if done >= expected && draining {
			select {
			case pcm := <-voice.pcm:
				if err := self.player.WritePCM(ctx, pcm); err != nil {
					return err
				}
				bytesWritten += len(pcm)
				restartTimer(drain, drainDur)

			case <-drain.C:
				log.Printf(
					"spoken id=%d voice=%s lines=%d pcm=%d",
					req.ID, req.Voice, len(lines), bytesWritten,
				)
				return nil

			case <-ctx.Done():
				return ctx.Err()
			}
			continue
		}

		// Normal phase: stream PCM to player and count done signals.
		select {
		case pcm := <-voice.pcm:
			if err := self.player.WritePCM(ctx, pcm); err != nil {
				return err
			}
			bytesWritten += len(pcm)

		case <-voice.done:
			done++
			if done >= expected {
				draining = true
				restartTimer(drain, drainDur)
			}

		case <-ctx.Done():
			return ctx.Err()
		}
	}
}

// speakPhonon sends the next line only after the preceding line's end
// marker. This also keeps a long request from filling both pipes at once.
func (self *Daemon) speakPhonon(ctx context.Context, voice *VoiceEngine, lines []string) (err error) {
	voice.mu.Lock()
	frames := voice.phononFrames
	voice.mu.Unlock()

	defer func() {
		if ctx.Err() != nil {
			err = ctx.Err()
		} else if err != nil {
			voice.Stop()
		}
	}()
	if frames == nil {
		return errors.New("Phonon stream is not available")
	}
linesLoop:
	for i, line := range lines {
		if strings.TrimSpace(line) == "" {
			continue
		}
		if err := ctx.Err(); err != nil {
			return err
		}
		if err := voice.WriteLines(lines[i : i+1]); err != nil {
			return err
		}
		for {
			select {
			case <-ctx.Done():
				return ctx.Err()
			case pcm, ok := <-frames:
				if !ok {
					return errors.New("Phonon stream ended before line completion")
				}
				if pcm == nil {
					continue linesLoop
				}
				if err := self.player.WritePCM(ctx, pcm); err != nil {
					return err
				}
			}
		}
	}
	return nil
}

// RunDispatcher pulls speak requests off the queue and processes
// them sequentially. Requests whose epoch doesn't match the
// current epoch are silently discarded (they were invalidated
// by a /clear).
func (self *Daemon) RunDispatcher() {
	for {
		select {
		case <-self.rootCtx.Done():
			return

		case req := <-self.queue:
			if req.Epoch != self.epoch.Load() {
				continue
			}

			if err := self.speak(req); err != nil && self.rootCtx.Err() == nil {
				log.Printf("speak %d/%s failed: %v",
					req.ID, req.Voice, err)
			}
		}
	}
}

// cancelPlayback interrupts synthesis before waiting on playMu. The caller
// resets or closes the player only after acquiring playMu, once no writer
// can still be using the old FIFO.
func (self *Daemon) cancelPlayback(clear bool) {
	self.currentMu.Lock()
	if self.currentStop != nil {
		self.currentStop()
	}
	if clear {
		self.epoch.Add(1)
	}
	self.currentMu.Unlock()

	// Closing stdin also releases a dispatcher blocked while feeding a long
	// request; waiting for playMu before stopping the engine could deadlock.
	if self.engine != nil {
		self.engine.Stop()
	}
}

func (self *Daemon) Stop(clear bool) {
	self.voiceMu.Lock()
	defer self.voiceMu.Unlock()
	self.startMu.Lock()
	defer self.startMu.Unlock()
	self.cancelPlayback(clear)
	self.playMu.Lock()
	defer self.playMu.Unlock()
	self.player.Stop()
	if self.engine != nil {
		if err := self.engine.Restart(self.rootCtx); err != nil {
			log.Printf("restart resident voice: %v", err)
		}
	}
}
