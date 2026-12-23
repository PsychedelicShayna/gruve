// Package clipboard reads the PRIMARY and CLIPBOARD selections via wl-paste or
// xclip/xsel. It persists when each of them last changed, so the most recently
// changed one can always be picked.
package clipboard

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"time"
)

// Plain text as Wayland clients offer it, most reliable encoding first.
var plainTextTypes = []string{
	"text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "TEXT", "STRING",
}

type clipboardState struct {
	Sources map[string]clipboardSourceState `json:"sources"`
}

type clipboardSourceState struct {
	Content    string    `json:"content"`
	Hash       string    `json:"hash"`
	ModifiedAt time.Time `json:"modified_at"`
}

type clipboardReading struct {
	Name    string
	Content string
}

type clipboardChoice struct {
	Name       string
	Content    string
	ModifiedAt time.Time
}

func isWaylandSession() bool {
	return os.Getenv("WAYLAND_DISPLAY") != "" || os.Getenv("XDG_SESSION_TYPE") == "wayland"
}

// readWaylandSelection asks only for plain text. wl-paste's own idea of text
// includes HTML and SVG, so a copied image would be read out as markup.
func readWaylandSelection(selection string) (string, error) {
	var args []string
	if selection == "primary" {
		args = append(args, "--primary")
	}

	offered, err := exec.Command("wl-paste", append(args, "--list-types")...).Output()
	if err != nil {
		return "", fmt.Errorf("wl-paste %s: %w", selection, err)
	}

	types := strings.Split(string(offered), "\n")
	for _, mime := range plainTextTypes {
		if !slices.Contains(types, mime) {
			continue
		}

		out, err := exec.Command("wl-paste", append(args, "--no-newline", "--type", mime)...).Output()
		if err != nil {
			return "", fmt.Errorf("wl-paste %s: %w", selection, err)
		}
		return string(out), nil
	}

	return "", fmt.Errorf("wl-paste %s: no plain text", selection)
}

// Read returns one selection, "primary" or "clipboard". It uses the
// compositor's native clipboard, without falling back to a potentially stale
// Xwayland selection in a Wayland session.
func Read(selection string) (string, error) {
	if isWaylandSession() {
		return readWaylandSelection(selection)
	}
	commands := [][]string{
		{"xclip", "-o", "-selection", selection},
		{"xsel", "-o", "--" + selection},
	}

	var last error

	for _, command := range commands {
		if _, err := exec.LookPath(command[0]); err != nil {
			continue
		}

		out, err := exec.Command(command[0], command[1:]...).Output()
		if err == nil {
			return string(out), nil
		}

		last = err
	}

	if last != nil {
		return "", last
	}

	return "", fmt.Errorf("xclip or xsel is required")
}

func computeTextHash(text string) string {
	sum := sha256.Sum256([]byte(text))
	return hex.EncodeToString(sum[:])
}

func loadClipboardState(path string) (clipboardState, error) {
	var state clipboardState

	data, err := os.ReadFile(path)
	if err != nil {
		if os.IsNotExist(err) {
			state.Sources = make(map[string]clipboardSourceState)
			return state, nil
		}
		return state, err
	}

	if err := json.Unmarshal(data, &state); err != nil {
		return state, err
	}

	if state.Sources == nil {
		state.Sources = make(map[string]clipboardSourceState)
	}

	return state, nil
}

// saveClipboardState writes state to a temp file and atomically
// renames it into place, so a crash mid-write doesn't corrupt
// the state.
func saveClipboardState(path string, state clipboardState) error {
	if err := os.MkdirAll(filepath.Dir(path), 0700); err != nil {
		return err
	}

	data, err := json.MarshalIndent(state, "", "  ")
	if err != nil {
		return err
	}
	data = append(data, '\n')

	tmp := path + ".tmp"

	if err := os.WriteFile(tmp, data, 0600); err != nil {
		return err
	}

	return os.Rename(tmp, path)
}

// nextMonotonicTimestamp returns the current time, but guarantees
// it's strictly after `after` (bumps by 1ns if the clock hasn't
// advanced).
func nextMonotonicTimestamp(now func() time.Time, after time.Time) time.Time {
	t := now().UTC()

	if !after.IsZero() && !t.After(after) {
		return after.Add(time.Nanosecond)
	}

	return t
}

func findLatestModifiedAt(state clipboardState) time.Time {
	var latest time.Time

	for _, source := range state.Sources {
		if source.ModifiedAt.After(latest) {
			latest = source.ModifiedAt
		}
	}

	return latest
}

func readClipboards() ([]clipboardReading, []string) {
	names := []string{"primary", "clipboard"}
	readings := make([]clipboardReading, 0, len(names))
	var readErrs []string

	for _, name := range names {
		content, err := Read(name)
		if err != nil {
			readErrs = append(readErrs, fmt.Sprintf("%s: %v", name, err))
			continue
		}
		readings = append(readings, clipboardReading{
			Name:    name,
			Content: content,
		})
	}

	return readings, readErrs
}

// updateClipboardState compares each clipboard reading against
// the persisted state. If the content hash changed, it assigns
// a new timestamp so toggle-primary can pick the most recently
// changed source. Returns the chosen source, whether a valid
// choice exists, and whether the state was modified (needs
// saving).
func updateClipboardState(
	state *clipboardState,
	readings []clipboardReading,
	now func() time.Time,
) (clipboardChoice, bool, bool) {
	if state.Sources == nil {
		state.Sources = make(map[string]clipboardSourceState)
	}

	latest := findLatestModifiedAt(*state)
	candidates := make([]clipboardChoice, 0, len(readings))
	dirty := false

	for _, reading := range readings {
		hash := computeTextHash(reading.Content)
		source := state.Sources[reading.Name]

		if source.Hash != hash || source.ModifiedAt.IsZero() {
			// Content changed (or first time seeing this source).
			source = clipboardSourceState{
				Content:    reading.Content,
				Hash:       hash,
				ModifiedAt: nextMonotonicTimestamp(now, latest),
			}
			latest = source.ModifiedAt
			state.Sources[reading.Name] = source
			dirty = true
		} else if source.Content != reading.Content {
			// Hash matches but raw content differs (shouldn't
			// normally happen with SHA-256, but handle it
			// defensively).
			source.Content = reading.Content
			state.Sources[reading.Name] = source
			dirty = true
		}

		if strings.TrimSpace(reading.Content) != "" {
			candidates = append(candidates, clipboardChoice{
				Name:       reading.Name,
				Content:    reading.Content,
				ModifiedAt: source.ModifiedAt,
			})
		}
	}

	// Pick the candidate with the latest modification time.
	var choice clipboardChoice
	ok := false

	for _, candidate := range candidates {
		if !ok || !candidate.ModifiedAt.Before(choice.ModifiedAt) {
			choice = candidate
			ok = true
		}
	}

	return choice, ok, dirty
}

// ReadNewest reads both selections, tracks which one changed most recently
// via the state file at path, and returns the newest non-empty content.
func ReadNewest(path string) (string, error) {
	state, err := loadClipboardState(path)
	if err != nil {
		return "", err
	}

	readings, readErrs := readClipboards()
	if len(readings) == 0 {
		return "", fmt.Errorf(
			"could not read PRIMARY or CLIPBOARD: %s",
			strings.Join(readErrs, "; "),
		)
	}

	choice, ok, dirty := updateClipboardState(&state, readings, time.Now)

	if dirty {
		if err := saveClipboardState(path, state); err != nil {
			return "", err
		}
	}

	if !ok {
		if len(readErrs) > 0 {
			return "", fmt.Errorf(
				"empty PRIMARY and CLIPBOARD selections (%s)",
				strings.Join(readErrs, "; "),
			)
		}
		return "", fmt.Errorf(
			"empty PRIMARY and CLIPBOARD selections",
		)
	}

	return choice.Content, nil
}
