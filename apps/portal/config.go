package main

import (
	"bufio"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"net/netip"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"time"
)

// config is read from a flat key=value file; '#' starts a comment.
// Every key has a default so an absent file is valid.
type config struct {
	Listen      string        // UDP address to bind, e.g. ":47225" or "192.0.2.10:47225"
	Token       string        // 1–32 UTF-8 bytes for encrypted networking; local paste needs no token
	SourceName  string        // PipeWire node name of the virtual microphone
	Description string        // human-readable name shown in mixers
	Rate        uint32        // sample rate, must match the phone
	Channels    uint8         // channel count, must match the phone
	MaxBuffer   time.Duration // audio buffered in the FIFO before frames are dropped (latency cap)
	Fifo        string        // path of the FIFO module-pipe-source reads from
	StatsEvery  time.Duration // interval between stats log lines; 0 disables

	Clipboard         bool        // accept phone clipboard text on the TCP control port (needs a token)
	PasteMethod       pasteMethod // what to do with received text: ctrl+v, ctrl+shift+v, ctrl+insert, p, type, none
	SessionDisplay    string      // X11 DISPLAY for clipboard/paste tools; empty = detect
	SessionWayland    string      // WAYLAND_DISPLAY for clipboard/paste tools; empty = detect
	SessionXauthority string      // XAUTHORITY for the X11 tools; empty = detect
	Health            bool
	Input             bool
	InputListen       []string
	InputAllow        []string // exact phone overlay IPs or DNS hostnames
	InputToken        string
	InputActions      map[string][]string // operator-owned absolute executable and literal argv
	PhonesFile        string
	TLSCert           string
	TLSKey            string
}

func defaultConfig() config {
	run := os.Getenv("XDG_RUNTIME_DIR")
	if run == "" {
		run = os.TempDir()
	}
	return config{
		Listen:      ":47225",
		SourceName:  "voiceportal",
		Description: "Voice Portal (phone mic)",
		Rate:        48000,
		Channels:    1,
		MaxBuffer:   150 * time.Millisecond,
		Fifo:        filepath.Join(run, "voiceportald.fifo"),
		StatsEvery:  30 * time.Second,

		Clipboard:   true,
		Health:      true,
		PasteMethod: pasteCtrlV,
	}
}

func defaultConfigPath() string {
	if d := os.Getenv("XDG_CONFIG_HOME"); d != "" {
		return filepath.Join(d, "voiceportald", "config")
	}
	home, _ := os.UserHomeDir()
	return filepath.Join(home, ".config", "voiceportald", "config")
}

func loadConfig(path string) (config, error) {
	c := defaultConfig()
	f, err := os.Open(path)
	if os.IsNotExist(err) {
		return c, nil
	}
	if err != nil {
		return c, err
	}
	defer f.Close()

	sc := bufio.NewScanner(f)
	for n := 1; sc.Scan(); n++ {
		line := strings.TrimSpace(sc.Text())
		if line == "" || line[0] == '#' {
			continue
		}
		key, val, ok := strings.Cut(line, "=")
		if !ok {
			return c, fmt.Errorf("%s:%d: expected key=value", path, n)
		}
		key, val = strings.TrimSpace(key), strings.TrimSpace(val)
		if err := c.set(key, val); err != nil {
			return c, fmt.Errorf("%s:%d: %w", path, n, err)
		}
	}
	if err := sc.Err(); err != nil {
		return c, err
	}
	return c, c.validate()
}

func (c *config) set(key, val string) error {
	if strings.HasPrefix(key, "input_action.") {
		name := strings.TrimPrefix(key, "input_action.")
		var argv []string
		if err := json.Unmarshal([]byte(val), &argv); err != nil {
			return fmt.Errorf("input_action: expected JSON argv")
		}
		if err := validateInputAction(name, argv); err != nil {
			return err
		}
		if c.InputActions == nil {
			c.InputActions = make(map[string][]string)
		}
		c.InputActions[name] = argv
		return nil
	}
	var err error
	switch key {
	case "listen":
		c.Listen = val
	case "token":
		c.Token = val
	case "source_name":
		c.SourceName = val
	case "description":
		c.Description = val
	case "rate":
		var v uint64
		v, err = strconv.ParseUint(val, 10, 32)
		c.Rate = uint32(v)
	case "channels":
		var v uint64
		v, err = strconv.ParseUint(val, 10, 8)
		c.Channels = uint8(v)
	case "max_buffer":
		c.MaxBuffer, err = time.ParseDuration(val)
	case "fifo":
		c.Fifo = val
	case "stats_every":
		c.StatsEvery, err = time.ParseDuration(val)
	case "clipboard":
		c.Clipboard, err = parseBool(val)
	case "health":
		c.Health, err = parseBool(val)
	case "input":
		c.Input, err = parseBool(val)
	case "input_listen":
		c.InputListen, err = parseInputList(val, validateInputListen)
	case "input_allow":
		c.InputAllow, err = parseInputList(val, validateInputPeer)
	case "input_token":
		c.InputToken = val
	case "phones_file":
		if !filepath.IsAbs(val) || filepath.Clean(val) != val {
			return fmt.Errorf("phones_file requires an absolute path")
		}
		c.PhonesFile = val
	case "tls_cert":
		c.TLSCert = val
	case "tls_key":
		c.TLSKey = val
	case "paste_method":
		c.PasteMethod, err = parsePasteMethod(val)
	case "session_display":
		c.SessionDisplay = val
	case "session_wayland_display":
		c.SessionWayland = val
	case "session_xauthority":
		c.SessionXauthority = val
	default:
		return fmt.Errorf("unknown key %q", key)
	}
	if err != nil {
		return fmt.Errorf("%s: %w", key, err)
	}
	return nil
}

func (c *config) validate() error {
	if len(c.Token) > tokenLen {
		return fmt.Errorf("token longer than %d bytes", tokenLen)
	}
	if c.Rate < 8000 || c.Rate > 192000 {
		return fmt.Errorf("rate %d out of range", c.Rate)
	}
	if c.Channels != 1 && c.Channels != 2 {
		return fmt.Errorf("channels must be 1 or 2, got %d", c.Channels)
	}
	if c.MaxBuffer < 20*time.Millisecond || c.MaxBuffer > 2*time.Second {
		return fmt.Errorf("max_buffer %s out of range (20ms..2s)", c.MaxBuffer)
	}
	if strings.ContainsAny(c.SourceName, " \"'=") || c.SourceName == "" {
		return fmt.Errorf("source_name %q must be non-empty without spaces or quotes", c.SourceName)
	}
	if strings.ContainsAny(c.Description, "\"'") {
		return fmt.Errorf("description must not contain quotes")
	}
	for name, argv := range c.InputActions {
		if err := validateInputAction(name, argv); err != nil {
			return err
		}
	}
	if c.Input {
		if len(c.InputListen) == 0 {
			return fmt.Errorf("input_listen must list at least one explicit local IP:port")
		}
		for _, endpoint := range c.InputListen {
			if err := validateInputListen(endpoint); err != nil {
				return fmt.Errorf("input_listen: %w", err)
			}
		}
		if len(c.InputAllow) == 0 {
			return fmt.Errorf("input_allow must list at least one exact phone overlay IP or DNS hostname")
		}
		for _, peer := range c.InputAllow {
			if err := validateInputPeer(peer); err != nil {
				return fmt.Errorf("input_allow: %w", err)
			}
		}
		secret, err := hex.DecodeString(c.InputToken)
		if err != nil || len(secret) != 16 || c.InputToken == c.Token {
			return fmt.Errorf("input_token must be 32 random hex characters, distinct from token")
		}
	}
	return nil
}

func validateInputAction(name string, argv []string) error {
	if !validInputActionName(name) {
		return fmt.Errorf("input_action: name must be 1–64 ASCII letters, digits, '_' or '-'")
	}
	if len(argv) == 0 || !filepath.IsAbs(argv[0]) {
		return fmt.Errorf("input_action: argv must start with an absolute executable path")
	}
	for _, arg := range argv {
		if strings.IndexByte(arg, 0) >= 0 {
			return fmt.Errorf("input_action: argv cannot contain NUL")
		}
	}
	return nil
}

func parseInputList(value string, validate func(string) error) ([]string, error) {
	values := strings.Split(value, ",")
	for i, entry := range values {
		values[i] = strings.TrimSpace(entry)
		if err := validate(values[i]); err != nil {
			return nil, err
		}
	}
	return values, nil
}

func validateInputListen(endpoint string) error {
	addr, err := netip.ParseAddrPort(endpoint)
	ip := addr.Addr().Unmap()
	if err != nil || addr.Port() == 0 || ip.Zone() != "" || ip.IsUnspecified() || ip.IsMulticast() {
		return fmt.Errorf("must list explicit local IP:port endpoints, never wildcards")
	}
	return nil
}

func validateInputPeer(peer string) error {
	if addr, err := netip.ParseAddr(peer); err == nil {
		addr = addr.Unmap()
		if addr.Zone() == "" && !addr.IsUnspecified() && !addr.IsMulticast() {
			return nil
		}
		return fmt.Errorf("must list exact unicast IPs or DNS hostnames")
	}
	name := strings.TrimSuffix(peer, ".")
	if len(name) == 0 || len(name) > 253 || strings.Trim(name, "0123456789.") == "" {
		return fmt.Errorf("must list exact unicast IPs or DNS hostnames")
	}
	for _, label := range strings.Split(name, ".") {
		if len(label) == 0 || len(label) > 63 || label[0] == '-' || label[len(label)-1] == '-' {
			return fmt.Errorf("must list exact unicast IPs or DNS hostnames")
		}
		for _, char := range label {
			if !(char >= 'a' && char <= 'z' || char >= 'A' && char <= 'Z' ||
				char >= '0' && char <= '9' || char == '-') {
				return fmt.Errorf("must list exact unicast IPs or DNS hostnames")
			}
		}
	}
	return nil
}

func parseBool(s string) (bool, error) {
	switch strings.ToLower(s) {
	case "on", "true", "yes", "1":
		return true, nil
	case "off", "false", "no", "0":
		return false, nil
	}
	return false, fmt.Errorf("want on or off, got %q", s)
}

// bytesPerSecond is the FIFO drain rate at the configured format.
func (c *config) bytesPerSecond() int {
	return int(c.Rate) * int(c.Channels) * 2
}
