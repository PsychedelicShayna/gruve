// config.go — Configuration types, TOML loading, path resolution,
// and default values for all settings of this program. Also
// provides helper functions for resolving voice/control socket
// paths.

package main

import (
	"archive/zip"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"sort"
	"strings"

	"github.com/pelletier/go-toml/v2"
)

const phononStyle = "phonon-31m"

var voiceLanguages = []VoiceLanguage{
	{[]string{"af_", "am_"}, "en-us", "English (US)"},
	// koko's bundled espeak-ng selects voices by file name: "en-gb" resolves to
	// nothing (zero phoneme tokens, silent or garbled audio), while "en" is the
	// "English (Great Britain)" voice file itself.
	{[]string{"bf_", "bm_"}, "en", "English (UK)"},
	{[]string{"ef_", "em_"}, "es", "Spanish"},
}

type Config struct {
	Daemon       DaemonConfig           `toml:"daemon"`
	Kokoro       KokoroConfig           `toml:"kokoro"`
	Player       PlayerConfig           `toml:"player"`
	Text         TextConfig             `toml:"text"`
	Voices       map[string]VoiceConfig `toml:"voice"`
	VoiceAliases map[string]string      `toml:"-"`
}

type DaemonConfig struct {
	RuntimeDir   string `toml:"runtime_dir"`
	SocketDir    string `toml:"socket_dir"`
	LogLevel     string `toml:"log_level"`
	DefaultVoice string `toml:"default_voice"`
}

type KokoroConfig struct {
	Binary   string `toml:"binary"`
	Root     string `toml:"root"`
	Model    string `toml:"model"`
	Data     string `toml:"data"`
	Language string `toml:"language"`
}

type PlayerConfig struct {
	AudioRate     int    `toml:"audio_rate"`
	AudioChannels int    `toml:"audio_channels"`
	AudioFormat   string `toml:"audio_format"`
}

type TextConfig struct {
	SoftChars     int      `toml:"soft_chars"`
	MaxChars      int      `toml:"max_chars"`
	DrainMs       int      `toml:"drain_ms"`
	DropChars     []string `toml:"drop_chars"`
	ReadablePaths bool     `toml:"readable_paths"`
}

type VoiceConfig struct {
	Enabled        bool    `toml:"enabled"` // Ignored legacy residency flag.
	Style          string  `toml:"style"`
	Speed          float64 `toml:"speed"`
	Socket         string  `toml:"socket"`
	InitialSilence int     `toml:"-"`
}

type VoiceLanguage struct {
	Prefixes []string
	Code     string
	Name     string
}

func homeDir() string {
	if home := os.Getenv("HOME"); home != "" {
		return home
	}

	home, err := os.UserHomeDir()
	if err != nil {
		return "."
	}

	return home
}

// expandPath resolves environment variables and leading ~ in a path.
func expandPath(path string) string {
	if path == "" {
		return ""
	}

	path = os.ExpandEnv(path)

	if path == "~" {
		return homeDir()
	}

	if strings.HasPrefix(path, "~/") {
		return filepath.Join(homeDir(), path[2:])
	}

	return path
}

func defaultConfigPath() string {
	if path := os.Getenv("BNUUY_TTS_CONFIG"); path != "" {
		return expandPath(path)
	}
	if xdg := os.Getenv("XDG_CONFIG_HOME"); xdg != "" {
		return filepath.Join(xdg, "bnuuy-tts", "config.toml")
	}
	return filepath.Join(homeDir(), ".config", "bnuuy-tts", "config.toml")
}

func defaultConfig() Config {
	home := homeDir()

	runtime := os.Getenv("XDG_RUNTIME_DIR")
	if runtime == "" {
		runtime = filepath.Join(
			os.TempDir(),
			fmt.Sprintf("bnuuy-tts-%d", os.Getuid()),
		)
	}

	return Config{
		Daemon: DaemonConfig{
			RuntimeDir:   filepath.Join(runtime, "bnuuy-tts"),
			SocketDir:    filepath.Join(runtime, "bnuuy-tts", "sockets"),
			LogLevel:     "info",
			DefaultVoice: "sarah",
		},

		Kokoro: KokoroConfig{
			Binary: "/usr/local/bin/koko",
			Root:   filepath.Join(home, ".local/share/kokoros"),
			Model: filepath.Join(
				home,
				".local/share/kokoros/checkpoints/kokoro-v1.0.onnx",
			),
			Data: filepath.Join(
				home,
				".local/share/kokoros/data/voices-v1.0.bin",
			),
			Language: "en-us",
		},

		Player: PlayerConfig{
			AudioRate:     24000,
			AudioChannels: 1,
			AudioFormat:   "floatle",
		},

		Text: TextConfig{
			SoftChars:     150,
			MaxChars:      280,
			DrainMs:       140,
			DropChars:     []string{"*", "#", "`"},
			ReadablePaths: true,
		},

		Voices: map[string]VoiceConfig{
			"bella": {
				Enabled: true,
				Style:   "af_bella",
				Speed:   0.86,
				Socket:  "bella.sock",
			},
			"emma": {
				Enabled: true,
				Style:   "bf_emma",
				Speed:   0.90,
				Socket:  "emma.sock",
			},
			"fable": {
				Enabled: true,
				Style:   "bm_fable",
				Speed:   0.88,
				Socket:  "fable.sock",
			},
			"george": {
				Enabled: false,
				Style:   "bm_george",
				Speed:   1.0,
				Socket:  "george.sock",
			},
			"heart": {
				Enabled: true,
				Style:   "af_heart",
				Speed:   0.88,
				Socket:  "heart.sock",
			},
			"sarah": {
				Enabled: true,
				Style:   "af_sarah",
				Speed:   0.92,
				Socket:  "sarah.sock",
			},
			"nicole": {
				Enabled: true,
				Style:   "af_nicole",
				Speed:   0.90,
				Socket:  "nicole.sock",
			},
		},
	}
}

// normalizeConfig fills in zero-value fields with sensible defaults and
// expands environment variables / tildes in paths.
func normalizeConfig(cfg *Config) {
	// Daemon paths.
	cfg.Daemon.RuntimeDir = expandPath(cfg.Daemon.RuntimeDir)
	cfg.Daemon.SocketDir = expandPath(cfg.Daemon.SocketDir)

	if cfg.Daemon.RuntimeDir == "" {
		def := defaultConfig()
		cfg.Daemon.RuntimeDir = def.Daemon.RuntimeDir
	}

	if cfg.Daemon.SocketDir == "" {
		cfg.Daemon.SocketDir = filepath.Join(cfg.Daemon.RuntimeDir, "sockets")
	}

	if cfg.Daemon.DefaultVoice == "" {
		cfg.Daemon.DefaultVoice = "sarah"
	}

	// Kokoro paths and defaults.
	cfg.Kokoro.Binary = expandPath(cfg.Kokoro.Binary)
	cfg.Kokoro.Root = expandPath(cfg.Kokoro.Root)
	cfg.Kokoro.Model = expandPath(cfg.Kokoro.Model)
	cfg.Kokoro.Data = expandPath(cfg.Kokoro.Data)

	if cfg.Kokoro.Binary == "" {
		cfg.Kokoro.Binary = "/usr/local/bin/koko"
	}

	if cfg.Kokoro.Language == "" {
		cfg.Kokoro.Language = "en-us"
	}

	// Player defaults.
	if cfg.Player.AudioRate == 0 {
		cfg.Player.AudioRate = 24000
	}

	if cfg.Player.AudioChannels == 0 {
		cfg.Player.AudioChannels = 1
	}

	if cfg.Player.AudioFormat == "" {
		cfg.Player.AudioFormat = "floatle"
	}

	// Text processing defaults.
	if cfg.Text.SoftChars == 0 {
		cfg.Text.SoftChars = 150
	}

	if cfg.Text.MaxChars == 0 {
		cfg.Text.MaxChars = 280
	}

	if cfg.Text.DrainMs == 0 {
		cfg.Text.DrainMs = 140
	}

	if len(cfg.Text.DropChars) == 0 {
		cfg.Text.DropChars = []string{"*", "#", "`"}
	}

	// Per-voice defaults.
	for name, voice := range cfg.Voices {
		if voice.Socket == "" {
			voice.Socket = name + ".sock"
		}

		if voice.Speed == 0 {
			voice.Speed = 1.0
		}

		cfg.Voices[name] = voice
	}
}

// Phonon has one exact style; Kokoro encodes language in style prefixes.
func findVoiceLanguage(style string) (VoiceLanguage, bool) {
	if style == phononStyle {
		return VoiceLanguage{Code: "en", Name: "English"}, true
	}
	for _, language := range voiceLanguages {
		for _, prefix := range language.Prefixes {
			if strings.HasPrefix(style, prefix) {
				return language, true
			}
		}
	}
	return VoiceLanguage{}, false
}

// phononPaths locates the helper beside this executable and its model directory.
func phononPaths() (string, string, error) {
	executable, err := os.Executable()
	if err != nil {
		return "", "", err
	}

	helper := filepath.Join(filepath.Dir(executable), "gruve-phonon")
	model := filepath.Join(homeDir(), ".local/share/bnuuy-tts/phonon-31m-en")
	return helper, model, nil
}

// isPhononInstalled keeps a voice that cannot start out of the pickers.
func isPhononInstalled() bool {
	helper, model, err := phononPaths()
	if err != nil {
		return false
	}

	_, helperErr := exec.LookPath(helper)
	_, modelErr := os.Stat(filepath.Join(model, "model.q8.gguf"))
	return helperErr == nil && modelErr == nil
}

// discoverVoices adds Phonon, if installed, after resolving the installed Kokoro roster.
// Legacy sections supply Kokoro speed/socket overrides and input aliases;
// their enabled flag no longer has meaning with just one resident engine.
func discoverVoices(cfg *Config) error {
	archive, err := zip.OpenReader(cfg.Kokoro.Data)
	if err != nil {
		return fmt.Errorf("read Kokoro voices: %w", err)
	}
	defer archive.Close()

	configuredVoices := cfg.Voices
	cfg.Voices = make(map[string]VoiceConfig)
	cfg.VoiceAliases = make(map[string]string)
	for _, entry := range archive.File {
		style, found := strings.CutSuffix(entry.Name, ".npy")
		if found && style == phononStyle {
			return fmt.Errorf("Kokoro archive contains reserved voice %q", phononStyle)
		}
		_, supported := findVoiceLanguage(style)
		if !found || !supported {
			continue
		}
		cfg.Voices[style] = VoiceConfig{
			Enabled: true,
			Style:   style,
			Speed:   1.0,
			Socket:  style + ".sock",
		}
	}
	aliases := make([]string, 0, len(configuredVoices))
	for alias := range configuredVoices {
		aliases = append(aliases, alias)
	}
	sort.Strings(aliases)
	for _, alias := range aliases {
		voice := configuredVoices[alias]
		if alias == phononStyle || voice.Style == phononStyle {
			return fmt.Errorf("voice %q conflicts with reserved voice %q", alias, phononStyle)
		}
		if _, found := cfg.Voices[voice.Style]; !found {
			continue
		}
		voice.Enabled = true
		cfg.Voices[voice.Style] = voice
		cfg.VoiceAliases[alias] = voice.Style
	}
	if isPhononInstalled() {
		cfg.Voices[phononStyle] = VoiceConfig{
			Enabled: true,
			Style:   phononStyle,
			Speed:   1,
			Socket:  phononStyle + ".sock",
		}
	}
	return nil
}

func loadConfig(path string) (Config, error) {
	cfg := defaultConfig()

	if path == "" {
		path = defaultConfigPath()
	}

	data, err := os.ReadFile(expandPath(path))

	if err != nil {
		if errors.Is(err, os.ErrNotExist) {
			normalizeConfig(&cfg)
			if err := discoverVoices(&cfg); err != nil {
				return Config{}, err
			}
			return cfg, nil
		}
		return Config{}, err
	}

	// Only explicit sections may override voices from the data file.
	cfg.Voices = make(map[string]VoiceConfig)
	if err := toml.Unmarshal(data, &cfg); err != nil {
		return Config{}, err
	}

	normalizeConfig(&cfg)
	if err := discoverVoices(&cfg); err != nil {
		return Config{}, err
	}
	return cfg, nil
}

func listSelectableVoices(cfg Config) []string {
	names := make([]string, 0, len(cfg.Voices))

	for name := range cfg.Voices {
		names = append(names, name)
	}

	sort.Strings(names)
	return names
}

func clipboardStatePath(cfg Config) string {
	return filepath.Join(cfg.Daemon.RuntimeDir, "clipboard-state.json")
}

func controlSocketPath(cfg Config) string {
	return filepath.Join(cfg.Daemon.SocketDir, "control.sock")
}

func voiceSocketPath(cfg Config, voice string) string {
	v := cfg.Voices[voice]

	name := v.Socket
	if name == "" {
		name = voice + ".sock"
	}

	if filepath.IsAbs(name) {
		return name
	}

	return filepath.Join(cfg.Daemon.SocketDir, name)
}
