// main.go — CLI entry point and subcommand dispatch for
// gruve-voices. Parses flags, routes to the appropriate
// subcommand handler, and prints usage.

package main

import (
	"context"
	"flag"
	"fmt"
	"log"
	"os"
	"os/signal"
	"path/filepath"
	"strings"
	"syscall"

	"github.com/PsychedelicShayna/gruve/deliver/clipboard"
)

func usage() {
	fmt.Print(`Usage: gruve-voices <command> [options]

Commands:
  daemon          run the Unix-socket speech daemon
  say             queue text for speech
  use VOICE [key=value ...]  replace/reconfigure the resident engine
  toggle-primary  stop playback, or speak newest PRIMARY/CLIPBOARD when idle
  selection       print newest PRIMARY/CLIPBOARD without speaking
  stop            interrupt current playback
  clear           interrupt playback and drop queued speech
  status          show daemon status
  voices          list selectable English/Spanish voices from the data file
  sockets         list socket paths

Common:
  --config PATH   TOML config path
  use parameters: speed=0.5..2.0, initial_silence=0..100 (tokens)

  say --voice X   switches the single resident engine to X before queueing
  say / toggle-primary without --voice use the resident voice
Examples:
  gruve-voices daemon
  gruve-voices say --voice george "hello"
  gruve-voices say --primary
  gruve-voices toggle-primary
  gruve-voices stop
`)
}

func configFlag(fs *flag.FlagSet) *string {
	return fs.String("config", defaultConfigPath(), "TOML config path")
}

// daemonBusy parses the /status response to check whether the daemon is
// currently speaking or has queued items.
func daemonBusy(status string) bool {
	for line := range strings.SplitSeq(status, "\n") {
		val, found := strings.CutPrefix(line, "speaking=")
		if found && val == "true" {
			return true
		}

		val, found = strings.CutPrefix(line, "queue_depth=")
		if found && val != "0" {
			return true
		}
	}

	return false
}

// resolveVoice chooses the startup default, falling back alphabetically when
// that style is missing. Configured short aliases remain accepted as input.
func resolveVoice(cfg Config, requested string) (string, error) {
	if requested == "" {
		requested = cfg.Daemon.DefaultVoice
		if alias, found := cfg.VoiceAliases[requested]; found {
			requested = alias
		}
		if _, found := cfg.Voices[requested]; found {
			return requested, nil
		}
		names := listSelectableVoices(cfg)
		if len(names) == 0 {
			return "", fmt.Errorf("no selectable voices")
		}
		return names[0], nil
	}
	if _, found := cfg.Voices[requested]; !found {
		if alias, found := cfg.VoiceAliases[requested]; found {
			requested = alias
		}
	}
	if _, found := cfg.Voices[requested]; !found {
		return "", fmt.Errorf("unknown voice %q", requested)
	}
	return requested, nil
}

func cmdDaemon(args []string) error {
	fs := flag.NewFlagSet("daemon", flag.ExitOnError)
	configPath := configFlag(fs)

	if err := fs.Parse(args); err != nil {
		return err
	}

	cfg, err := loadConfig(*configPath)
	if err != nil {
		return err
	}

	ctx, stop := signal.NotifyContext(
		context.Background(),
		os.Interrupt, syscall.SIGTERM,
	)
	defer stop()

	return runDaemon(ctx, cfg)
}

func useVoice(cfg Config, name string, settings ...string) (string, error) {
	command := strings.Join(append([]string{"/voice", name}, settings...), " ")
	reply, err := sendToSocket(controlSocketPath(cfg), command+"\n")
	if err != nil {
		return "", err
	}
	if strings.HasPrefix(reply, "ERR") {
		return reply, fmt.Errorf("%s", strings.TrimSpace(reply))
	}
	return reply, nil
}

func cmdUse(args []string) error {
	flags := flag.NewFlagSet("use", flag.ExitOnError)
	configPath := configFlag(flags)
	if err := flags.Parse(args); err != nil {
		return err
	}
	if flags.NArg() < 1 {
		return fmt.Errorf("usage: gruve-voices use [--config PATH] VOICE [key=value ...]")
	}
	cfg, err := loadConfig(*configPath)
	if err != nil {
		return err
	}
	reply, err := useVoice(cfg, flags.Arg(0), flags.Args()[1:]...)
	fmt.Print(reply)
	return err
}

func speechSocketPath(cfg Config, requested string) (string, error) {
	if requested == "" {
		return filepath.Join(cfg.Daemon.SocketDir, "active.sock"), nil
	}
	name, err := resolveVoice(cfg, requested)
	if err != nil {
		return "", err
	}
	status, err := sendToSocket(controlSocketPath(cfg), "/status\n")
	if err != nil {
		return "", err
	}
	resident := false
	for line := range strings.SplitSeq(status, "\n") {
		if line == "current_voice="+name {
			resident = true
			break
		}
	}
	if !resident {
		if _, err := useVoice(cfg, name); err != nil {
			return "", err
		}
	}
	return voiceSocketPath(cfg, name), nil
}

// speakText queues text for the voice at socketPath and prints its answer.
func speakText(socketPath, text string) error {
	reply, err := sendToSocket(socketPath, text)
	if err != nil {
		return err
	}
	if strings.HasPrefix(reply, "ERR") {
		return fmt.Errorf("%s", strings.TrimSpace(reply))
	}
	fmt.Print(reply)
	return nil
}

func cmdSay(args []string) error {
	fs := flag.NewFlagSet("say", flag.ExitOnError)
	configPath := configFlag(fs)
	voice := fs.String("voice", "", "switch resident voice before speaking")
	primary := fs.Bool("primary", false, "read PRIMARY selection")
	copied := fs.Bool("clipboard", false, "read CLIPBOARD selection")

	if err := fs.Parse(args); err != nil {
		return err
	}

	if *primary && *copied {
		return fmt.Errorf("--primary and --clipboard are mutually exclusive")
	}

	cfg, err := loadConfig(*configPath)
	if err != nil {
		return err
	}

	text, err := resolveInputText(fs.Args(), *primary, *copied)
	if err != nil {
		return err
	}

	text = strings.TrimSpace(text)
	if text == "" {
		return fmt.Errorf("empty text")
	}

	socketPath, err := speechSocketPath(cfg, *voice)
	if err != nil {
		return err
	}
	return speakText(socketPath, text)
}

func cmdControl(args []string, command string) error {
	fs := flag.NewFlagSet(strings.TrimPrefix(command, "/"), flag.ExitOnError)
	configPath := configFlag(fs)

	if err := fs.Parse(args); err != nil {
		return err
	}

	cfg, err := loadConfig(*configPath)
	if err != nil {
		return err
	}

	reply, err := sendToSocket(controlSocketPath(cfg), command+"\n")
	if err != nil {
		return err
	}

	fmt.Print(reply)
	return nil
}

// cmdTogglePrimary checks if the daemon is currently speaking — if so, stops
// it. Otherwise, reads the newest clipboard/primary content and sends it
// for synthesis.
func cmdTogglePrimary(args []string) error {
	fs := flag.NewFlagSet("toggle-primary", flag.ExitOnError)
	configPath := configFlag(fs)
	voice := fs.String("voice", "", "voice name")

	if err := fs.Parse(args); err != nil {
		return err
	}

	cfg, err := loadConfig(*configPath)
	if err != nil {
		return err
	}

	// If the daemon is busy (playing or has queued items), stop it.
	status, err := sendToSocket(controlSocketPath(cfg), "/status\n")
	if err != nil {
		return err
	}

	if daemonBusy(status) {
		reply, err := sendToSocket(controlSocketPath(cfg), "/stop\n")
		if err != nil {
			return err
		}
		fmt.Print(reply)
		return nil
	}

	// Daemon is idle — read the newest clipboard content and speak it.
	text, err := clipboard.ReadNewest(clipboardStatePath(cfg))
	if err != nil {
		return err
	}

	text = strings.TrimSpace(text)
	if text == "" {
		return fmt.Errorf("empty PRIMARY and CLIPBOARD selections")
	}

	socketPath, err := speechSocketPath(cfg, *voice)
	if err != nil {
		return err
	}

	return speakText(socketPath, text)
}

func cmdVoices(args []string) error {
	fs := flag.NewFlagSet("voices", flag.ExitOnError)
	configPath := configFlag(fs)

	if err := fs.Parse(args); err != nil {
		return err
	}

	cfg, err := loadConfig(*configPath)
	if err != nil {
		return err
	}

	defaultVoice, err := resolveVoice(cfg, "")
	if err != nil {
		return err
	}
	for _, name := range listSelectableVoices(cfg) {
		voice := cfg.Voices[name]
		language, _ := findVoiceLanguage(voice.Style)
		fmt.Printf(
			"%s\t%s\tspeed=%g\tdefault=%t\tlanguage=%s\tlanguage_name=%s\tinitial_silence=%d\n",
			name, voice.Style, voice.Speed, name == defaultVoice,
			language.Code, language.Name, voice.InitialSilence,
		)
	}

	return nil
}

func cmdSockets(args []string) error {
	fs := flag.NewFlagSet("sockets", flag.ExitOnError)
	configPath := configFlag(fs)

	if err := fs.Parse(args); err != nil {
		return err
	}

	cfg, err := loadConfig(*configPath)
	if err != nil {
		return err
	}

	fmt.Printf("control\t%s\n", controlSocketPath(cfg))

	for _, name := range listSelectableVoices(cfg) {
		fmt.Printf("%s\t%s\n", name, voiceSocketPath(cfg, name))
	}

	return nil
}

func cmdSelection(args []string) error {
	fs := flag.NewFlagSet("selection", flag.ExitOnError)
	configPath := configFlag(fs)
	if err := fs.Parse(args); err != nil {
		return err
	}
	cfg, err := loadConfig(*configPath)
	if err != nil {
		return err
	}
	text, err := clipboard.ReadNewest(clipboardStatePath(cfg))
	if err != nil {
		return err
	}
	fmt.Print(text)
	return nil
}

func main() {
	log.SetFlags(log.LstdFlags | log.Lmicroseconds)

	if len(os.Args) < 2 {
		usage()
		os.Exit(2)
	}

	var err error

	switch os.Args[1] {
	case "daemon":
		err = cmdDaemon(os.Args[2:])
	case "say":
		err = cmdSay(os.Args[2:])
	case "use":
		err = cmdUse(os.Args[2:])
	case "toggle-primary":
		err = cmdTogglePrimary(os.Args[2:])
	case "selection":
		err = cmdSelection(os.Args[2:])
	case "stop":
		err = cmdControl(os.Args[2:], "/stop")
	case "clear":
		err = cmdControl(os.Args[2:], "/clear")
	case "status":
		err = cmdControl(os.Args[2:], "/status")
	case "voices":
		err = cmdVoices(os.Args[2:])
	case "sockets":
		err = cmdSockets(os.Args[2:])
	case "help", "-h", "--help":
		usage()
	default:
		err = fmt.Errorf("unknown subcommand %q", os.Args[1])
	}

	if err != nil {
		fmt.Fprintf(os.Stderr, "gruve-voices: %v\n", err)
		os.Exit(1)
	}
}
