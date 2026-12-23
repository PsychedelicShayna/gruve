package main

import (
	"context"
	"errors"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"

	audio "github.com/PsychedelicShayna/gruve/sound/player"
)

func TestPhononFrames(t *testing.T) {
	for _, tc := range []struct {
		name string
		wire string
	}{
		{"partial header", "\x04\x00"},
		{"partial payload", "\x08\x00\x00\x00abcd"},
		{"unaligned", "\x03\x00\x00\x00abc"},
		{"oversized", "\x04\x40\x00\x00" + strings.Repeat("x", 16388)},
	} {
		t.Run(tc.name, func(t *testing.T) {
			ready := make(chan struct{}, 1)
			frames := make(chan []byte, 8)
			// Ready, a complete line and the broken frame share one read buffer.
			wire := "READY\n\x04\x00\x00\x00abcd\x00\x00\x00\x00" + tc.wire
			readPhonon(context.Background(), strings.NewReader(wire), ready, frames)
			select {
			case <-ready:
			default:
				t.Fatal("missing readiness signal")
			}
			if pcm, ok := <-frames; !ok || string(pcm) != "abcd" {
				t.Fatalf("first chunk = %q, open = %t", pcm, ok)
			}
			if end, ok := <-frames; !ok || end != nil {
				t.Fatalf("line end = %v, open = %t", end, ok)
			}
			select {
			case _, ok := <-frames:
				if ok {
					t.Fatal("malformed frame reached playback")
				}
			default:
				t.Fatal("reader left failed stream open")
			}
		})
	}
}

// Run the real sibling lookup in a private directory, never next to an
// installed binary. The subprocess deadline also bounds cancellation deadlocks.
func TestPhononResident(t *testing.T) {
	exe, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	if os.Getenv("GRUVE_TEST_RESIDENT_EXE") == exe {
		testPhononResident(t, filepath.Dir(exe))
		return
	}
	dir := t.TempDir()
	child := filepath.Join(dir, "resident.test")
	src, err := os.Open(exe)
	if err != nil {
		t.Fatal(err)
	}
	defer src.Close()
	dst, err := os.OpenFile(child, os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0700)
	if err != nil {
		t.Fatal(err)
	}
	_, err = io.Copy(dst, src)
	if closeErr := dst.Close(); err != nil || closeErr != nil {
		t.Fatal(errors.Join(err, closeErr))
	}
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	cmd := exec.CommandContext(ctx, child, "-test.run=^TestPhononResident$")
	cmd.Env = append(os.Environ(), "GRUVE_TEST_RESIDENT_EXE="+child, "HOME="+dir)
	if output, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("resident test: %v\n%s", err, output)
	}
}

func testPhononResident(t *testing.T, dir string) {
	const phonon = "phonon-31m"
	cfg := defaultConfig()
	cfg.Daemon.SocketDir = dir
	cfg.Kokoro.Root = dir
	cfg.Kokoro.Binary = filepath.Join(dir, "koko")
	cfg.Voices[phonon] = VoiceConfig{Style: phonon, Speed: 1, Enabled: true}
	if err := os.WriteFile(cfg.Kokoro.Binary, []byte(`#!/bin/sh
printf 'data\000\000\000\000'
printf 'Entering streaming mode\n' >&2
while read -r line; do
    printf 'koko'
    printf 'Audio written to stdout\n' >&2
done
`), 0700); err != nil {
		t.Fatal(err)
	}
	helper := filepath.Join(dir, "gruve-phonon")
	if err := os.WriteFile(helper, []byte(`#!/bin/sh
printf 'READY\n'
while read -r line; do
    case "$line" in
        Long*) printf '\004\000\000\000live'; read -r unexpected; exit 1 ;;
        Tail*) for i in 1 2 3; do printf '\000\100\000\000'; head -c 16384 /dev/zero; done; printf '\000\000\000\000' ;;
        Broken*) printf '\010\000\000\000part'; exec 1>&-; read -r unexpected; exit 1 ;;
        *) printf '\004\000\000\000next\000\000\000\000' ;;
    esac
done
`), 0700); err != nil {
		t.Fatal(err)
	}
	// A pipe exercises WritePCM without creating a libmpv handle or audio output.
	sink, writer, err := os.Pipe()
	if err != nil {
		t.Fatal(err)
	}
	defer sink.Close()
	d := &Daemon{
		cfg:     cfg,
		rootCtx: context.Background(),
		player:  audio.OnPipe(writer, audio.Format{Encoding: "floatle", Rate: 24000, Channels: 1}),
		queue:   make(chan SpeakRequest, 1),
	}
	defer d.Close()
	checkPCM := func(want string) {
		t.Helper()
		if err := sink.SetReadDeadline(time.Now().Add(2 * time.Second)); err != nil {
			t.Fatal(err)
		}
		buf := make([]byte, len(want))
		if _, err := io.ReadFull(sink, buf); err != nil || string(buf) != want {
			t.Fatalf("PCM = %q, want %q: %v", buf, want, err)
		}
	}
	checkResident := func(name string) {
		t.Helper()
		active, err := os.Readlink(filepath.Join(dir, "active.sock"))
		if err != nil || active != voiceSocketPath(cfg, name) || d.currentVoice != name {
			t.Fatalf("resident = %q, active = %q, want %q: %v", d.currentVoice, active, name, err)
		}
		if info, err := os.Stat(active); err != nil || info.Mode()&os.ModeSocket == 0 {
			t.Fatalf("resident socket unavailable: %v", err)
		}
	}
	if err := d.UseVoice(phonon); err != nil {
		t.Fatal(err)
	}
	checkResident(phonon)
	old := SpeakRequest{Voice: phonon, Epoch: d.epoch.Load(), Text: strings.Repeat("Long sentence. ", 100)}
	result := make(chan error, 1)
	go func() { result <- d.speak(old) }()
	checkPCM("live") // Helper is blocked before the first end marker.
	d.Stop(true)
	if err := <-result; !errors.Is(err, context.Canceled) {
		t.Fatalf("interrupted synthesis: %v", err)
	}
	if d.epoch.Load() == old.Epoch {
		t.Fatal("stop did not invalidate queued speech")
	}
	if err := d.speak(old); err != nil {
		t.Fatal(err)
	}
	fresh := SpeakRequest{Voice: phonon, Epoch: d.epoch.Load(), Text: "Fresh speech."}
	if err := d.speak(fresh); err != nil {
		t.Fatal(err)
	}
	checkPCM("next")
	// A plain stop interrupts the current request and keeps the queued one.
	epoch := d.epoch.Load()
	d.queue <- fresh
	old.Epoch = epoch
	go func() { result <- d.speak(old) }()
	checkPCM("live")
	d.Stop(false)
	if err := <-result; !errors.Is(err, context.Canceled) {
		t.Fatalf("stopped synthesis: %v", err)
	}
	if d.epoch.Load() != epoch || len(d.queue) != 1 {
		t.Fatal("stop dropped the queued request")
	}
	if err := d.speak(<-d.queue); err != nil {
		t.Fatal(err)
	}
	checkPCM("next")
	// Half a second of sound is still to be heard when synthesis is done. A toggle has to stop
	// it, not start again.
	fresh.Text = "Tail."
	go func() { result <- d.speak(fresh) }()
	checkPCM(strings.Repeat("\x00", 3*16384))
	if err := <-result; err != nil {
		t.Fatal(err)
	}
	if !daemonBusy(d.Status()) {
		t.Fatal("idle while the last sound is still playing")
	}
	d.Stop(false)
	if daemonBusy(d.Status()) {
		t.Fatal("busy after it was stopped")
	}
	fresh.Text = "Broken stream."
	if err := d.speak(fresh); err == nil {
		t.Fatal("truncated stream reported success")
	}
	d.engine.mu.Lock()
	running := d.engine.cmd != nil
	d.engine.mu.Unlock()
	if running {
		t.Fatal("failed helper was not stopped")
	}
	// A valid Kokoro choice fails at exec, after the old voice is retired.
	// The replacement Phonon must accept speech through the published socket.
	original := d.engine
	if err := os.Rename(cfg.Kokoro.Binary, cfg.Kokoro.Binary+".away"); err != nil {
		t.Fatal(err)
	}
	if err := d.UseVoice("bella"); err == nil || d.engine == original {
		t.Fatal("missing Kokoro binary did not trigger rollback")
	}
	checkResident(phonon)
	reply, err := sendToSocket(filepath.Join(dir, "active.sock"), "Restored speech.")
	if err != nil || !strings.Contains(reply, "voice="+phonon) {
		t.Fatalf("restored socket: %q, %v", reply, err)
	}
	if err := d.speak(<-d.queue); err != nil {
		t.Fatal(err)
	}
	checkPCM("next")
	if err := os.Rename(cfg.Kokoro.Binary+".away", cfg.Kokoro.Binary); err != nil {
		t.Fatal(err)
	}
	if err := d.UseVoice("bella", "speed=1.2"); err != nil {
		t.Fatal(err)
	}
	checkKokoro := func() {
		t.Helper()
		checkResident("bella")
		if err := d.speak(SpeakRequest{Voice: "bella", Epoch: d.epoch.Load(), Text: "Hello."}); err != nil {
			t.Fatal(err)
		}
		checkPCM("koko")
	}
	checkKokoro()
	previous := d.engine
	if err := os.WriteFile(helper, []byte("#!/bin/sh\nexit 1\n"), 0700); err != nil {
		t.Fatal(err)
	}
	if err := d.UseVoice(phonon); err == nil {
		t.Fatal("accepted helper that exited before readiness")
	}
	checkKokoro()
	if previous == d.engine || d.engine.voice.Speed != 1.2 {
		t.Fatal("rollback did not restart Kokoro with its previous settings")
	}
	if _, err := os.Lstat(voiceSocketPath(cfg, phonon)); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("unexpected Phonon socket after rollback: %v", err)
	}
}
