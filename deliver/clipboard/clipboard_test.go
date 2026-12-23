package clipboard

import (
	"os"
	"path/filepath"
	"testing"
	"time"
)

func TestUpdateClipboardStatePrefersChangedClipboardThenKeepsIt(t *testing.T) {
	var base = time.Date(2026, 6, 9, 12, 0, 0, 0, time.UTC)

	var state = clipboardState{
		Sources: map[string]clipboardSourceState{
			"primary": {
				Content:    "old primary",
				Hash:       computeTextHash("old primary"),
				ModifiedAt: base,
			},
			"clipboard": {
				Content:    "old clipboard",
				Hash:       computeTextHash("old clipboard"),
				ModifiedAt: base.Add(time.Second),
			},
		}}

	choice, ok, dirty :=
		updateClipboardState(
			&state,
			[]clipboardReading{
				{Name: "primary", Content: "old primary"},
				{Name: "clipboard", Content: "new clipboard"},
			},
			func() time.Time {
				return base.Add(2 * time.Second)
			})

	if !ok {
		t.Fatal("expected a clipboard choice")
	}

	if !dirty {
		t.Fatal("expected changed clipboard to dirty state")
	}

	if choice.Name != "clipboard" || choice.Content != "new clipboard" {
		t.Fatalf("expected clipboard choice, got %q %q",
			choice.Name, choice.Content)
	}

	choice, ok, dirty =
		updateClipboardState(
			&state,
			[]clipboardReading{
				{Name: "primary", Content: "old primary"},
				{Name: "clipboard", Content: "new clipboard"},
			},
			func() time.Time {
				return base.Add(3 * time.Second)
			})

	if !ok {
		t.Fatal("expected a clipboard choice")
	}

	if dirty {
		t.Fatal("unchanged clipboards should not dirty state")
	}

	if choice.Name != "clipboard" {
		t.Fatalf(
			"expected stored newer clipboard to remain selected, got %q",
			choice.Name,
		)
	}
}

func TestUpdateClipboardStatePrefersLaterPrimaryChange(t *testing.T) {
	var base = time.Date(2026, 6, 9, 12, 0, 0, 0, time.UTC)

	var state = clipboardState{
		Sources: map[string]clipboardSourceState{
			"primary": {
				Content:    "old primary",
				Hash:       computeTextHash("old primary"),
				ModifiedAt: base,
			},
			"clipboard": {
				Content:    "new clipboard",
				Hash:       computeTextHash("new clipboard"),
				ModifiedAt: base.Add(time.Second),
			},
		}}

	choice, ok, dirty :=
		updateClipboardState(
			&state,
			[]clipboardReading{
				{Name: "primary", Content: "new primary"},
				{Name: "clipboard", Content: "new clipboard"},
			},
			func() time.Time {
				return base.Add(2 * time.Second)
			})

	if !ok {
		t.Fatal("expected a clipboard choice")
	}

	if !dirty {
		t.Fatal("expected changed primary to dirty state")
	}

	if choice.Name != "primary" || choice.Content != "new primary" {
		t.Fatalf("expected primary choice, got %q %q",
			choice.Name, choice.Content)
	}
}

// Fakes stand in for the clipboard tools. xclip must never be asked.
func TestWaylandSelectionIsPlainTextOnly(t *testing.T) {
	dir := t.TempDir()
	for name, script := range map[string]string{
		"wl-paste": `#!/bin/sh
case "$*" in
    *--list-types*) printf '%s\n' "$OFFERED" ;;
    *) printf 'read:%s' "$*" ;;
esac
`,
		"xclip": "#!/bin/sh\nprintf stale\n",
	} {
		if err := os.WriteFile(filepath.Join(dir, name), []byte(script), 0700); err != nil {
			t.Fatal(err)
		}
	}
	t.Setenv("PATH", dir)
	t.Setenv("WAYLAND_DISPLAY", "")
	t.Setenv("XDG_SESSION_TYPE", "wayland")

	t.Setenv("OFFERED", "text/html\ntext/plain\nUTF8_STRING")
	got, err := Read("primary")
	if want := "read:--primary --no-newline --type UTF8_STRING"; err != nil || got != want {
		t.Fatalf("selection = %q, %v, want %q", got, err, want)
	}

	t.Setenv("OFFERED", "text/html\nimage/svg+xml\nimage/png")
	if got, err := Read("clipboard"); err == nil {
		t.Fatalf("copied image was read as %q", got)
	}

	t.Setenv("XDG_SESSION_TYPE", "x11")
	if got, err := Read("clipboard"); err != nil || got != "stale" {
		t.Fatalf("X11 selection = %q, %v", got, err)
	}
}
