package main

import (
	"archive/zip"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func kokoroTestArchive(t *testing.T, styles ...string) string {
	t.Helper()
	path := filepath.Join(t.TempDir(), "voices.bin")
	file, err := os.Create(path)
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	archive := zip.NewWriter(file)
	for _, style := range styles {
		if _, err := archive.Create(style + ".npy"); err != nil {
			t.Fatal(err)
		}
	}
	if err := archive.Close(); err != nil {
		t.Fatal(err)
	}
	return path
}

func TestDiscoverPhononAlongsideKokoro(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	cfg := defaultConfig()
	cfg.Kokoro.Data = kokoroTestArchive(t, "af_sarah")
	if err := discoverVoices(&cfg); err != nil || len(cfg.Voices) != 1 {
		t.Fatalf("Phonon offered without being installed: %+v, %v", cfg.Voices, err)
	}

	helper, model, err := phononPaths()
	if err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(model, 0700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(model, "model.q8.gguf"), nil, 0600); err != nil {
		t.Fatal(err)
	}
	// Exclusive, so a test binary built beside a real helper cannot replace it.
	file, err := os.OpenFile(helper, os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0700)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.Remove(helper) })
	if err := file.Close(); err != nil {
		t.Fatal(err)
	}

	cfg = defaultConfig()
	cfg.Kokoro.Data = kokoroTestArchive(t, "af_sarah", "phonon-31m-extra")
	if err := discoverVoices(&cfg); err != nil {
		t.Fatal(err)
	}
	want := VoiceConfig{Enabled: true, Style: "phonon-31m", Speed: 1, Socket: "phonon-31m.sock"}
	if got := cfg.Voices["phonon-31m"]; got != want {
		t.Fatalf("Phonon voice = %+v, want %+v", got, want)
	}
	if len(cfg.Voices) != 2 || cfg.VoiceAliases[cfg.Daemon.DefaultVoice] != "af_sarah" || cfg.Voices["af_sarah"].Speed != 0.92 {
		t.Fatalf("unexpected roster or default: %+v, aliases %+v", cfg.Voices, cfg.VoiceAliases)
	}
	if language, ok := findVoiceLanguage(want.Style); !ok || language.Code != "en" || language.Name != "English" {
		t.Fatalf("Phonon language = %+v, found = %t", language, ok)
	}
	if _, ok := findVoiceLanguage("phonon-31m-extra"); ok {
		t.Fatal("Phonon must not match by prefix")
	}
}

func TestRejectPhononNameConflicts(t *testing.T) {
	for _, tc := range []struct{ name, style, alias, target string }{
		{"archive", "phonon-31m", "", ""},
		{"alias", "af_sarah", "phonon-31m", "af_sarah"},
		{"override", "af_sarah", "custom", "phonon-31m"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			cfg := defaultConfig()
			cfg.Kokoro.Data = kokoroTestArchive(t, tc.style)
			if tc.alias != "" {
				cfg.Voices[tc.alias] = VoiceConfig{Style: tc.target}
			}
			if err := discoverVoices(&cfg); err == nil || !strings.Contains(err.Error(), "phonon-31m") {
				t.Fatalf("expected reserved name error, got %v", err)
			}
		})
	}
}

func TestPhononRejectsKokoroParameters(t *testing.T) {
	voice := VoiceConfig{Style: phononStyle, Speed: 1}
	if got, err := applyVoiceParameters(voice, nil); err != nil || got != voice {
		t.Fatalf("unmodified voice = %+v, error = %v", got, err)
	}
	for _, setting := range []string{"speed=1", "initial_silence=0"} {
		if _, err := applyVoiceParameters(voice, []string{setting}); err == nil {
			t.Errorf("accepted %s for Phonon", setting)
		}
	}
}
