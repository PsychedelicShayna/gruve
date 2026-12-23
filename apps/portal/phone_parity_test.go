//go:build linux

package main

import (
	"bufio"
	"context"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

// Both readers get the same private, disposable registry. Credentials travel
// only over stdin. Keep bearer bytes and the probe's raw output out of failures.
type registryProbe struct {
	*testing.T
	goRegistry *phoneRegistry
	in         io.Writer
	out        *bufio.Scanner
	permits    []*phonePermit
}

func parityOK(t *testing.T, err error) {
	t.Helper()
	if err != nil {
		t.Fatal(err)
	}
}

func openPair(t *testing.T, path string, watch bool) *registryProbe {
	t.Helper()
	var r *phoneRegistry
	if watch {
		var stop func()
		var err error
		r, stop, err = watchPhones(path, nil)
		parityOK(t, err)
		t.Cleanup(stop)
	} else if path != "" {
		r = &phoneRegistry{path: path}
		parityOK(t, r.reload())
	}
	if path == "" {
		path = "-"
	}
	args := []string{path}
	if !watch {
		args = append(args, "--manual")
	}
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	t.Cleanup(cancel)
	cmd := exec.CommandContext(ctx, os.Getenv("PORTAL_RUST_PHONE_PROBE"), args...)
	cmd.Dir = t.TempDir()
	cmd.Env = []string{"HOME=" + cmd.Dir}
	cmd.WaitDelay = time.Second
	in, err := cmd.StdinPipe()
	parityOK(t, err)
	out, err := cmd.StdoutPipe()
	parityOK(t, err)
	parityOK(t, cmd.Start())
	t.Cleanup(func() {
		in.Close()
		if err := cmd.Wait(); err != nil {
			t.Errorf("registry probe exit: %v", err)
		}
	})
	p := &registryProbe{T: t, goRegistry: r, in: in, out: bufio.NewScanner(out)}
	if p.read() != "ready" {
		t.Fatal("Rust rejected the initial Go registry")
	}
	return p
}

func (p *registryProbe) read() string {
	p.Helper()
	if !p.out.Scan() {
		p.Fatal("registry probe stopped responding")
	}
	return p.out.Text()
}

func (p *registryProbe) ask(format string, args ...any) string {
	p.Helper()
	_, err := fmt.Fprintf(p.in, format+"\n", args...)
	parityOK(p.T, err)
	return p.read()
}

func (p *registryProbe) auth(scope, token, shared, want string) int {
	p.Helper()
	permit, ok := p.goRegistry.authorize(tok(token), tok(shared), scope == "input")
	reply := p.ask("auth %s %x %x", scope, token, shared)
	if want == "" {
		if ok || reply != "denied" {
			p.Fatalf("unexpected %s grant (Go accepted=%t)", scope, ok)
		}
		return -1
	}
	handle := len(p.permits)
	if !ok || !permit.valid() || reply != fmt.Sprintf("ok %d %s", handle, want) {
		p.Fatalf("expected %s grant %d for %s (Go accepted=%t)", scope, handle, want, ok)
	}
	if p.goRegistry != nil {
		key := want
		if key == "shared" {
			key = ""
		}
		p.goRegistry.mu.Lock()
		same := permit == p.goRegistry.active[key]
		p.goRegistry.mu.Unlock()
		if !same {
			p.Fatal("Go returned the wrong owner")
		}
	}
	p.permits = append(p.permits, permit)
	return handle
}

func (p *registryProbe) same(a, b int, want bool) {
	p.Helper()
	answer := p.ask("same %d %d", a, b)
	if (p.permits[a] == p.permits[b]) != want || answer != yesNo(want) {
		p.Fatalf("wrong permit generation for %d and %d", a, b)
	}
}

func yesNo(b bool) string {
	if b {
		return "yes"
	}
	return "no"
}

// A valid query inspects only the existing permit. A new authorization or
// reload during this wait would mask a broken file watcher.
func (p *registryProbe) valid(handle int, want bool) {
	p.Helper()
	until := time.Now().Add(time.Second)
	for {
		goValid := p.permits[handle].valid()
		answer := p.ask("valid %d", handle)
		if goValid == want && answer == yesNo(want) {
			return
		}
		if want || time.Now().After(until) || (answer != "yes" && answer != "no") {
			p.Fatalf("unexpected live state for permit %d (Go valid=%t)", handle, goValid)
		}
		time.Sleep(5 * time.Millisecond)
	}
}

func TestPhoneRegistryParity(t *testing.T) {
	bin := os.Getenv("PORTAL_RUST_PHONE_PROBE")
	if bin == "" {
		t.Skip("set PORTAL_RUST_PHONE_PROBE to the absolute path of the Rust phone_probe example")
	}
	if !filepath.IsAbs(bin) {
		t.Fatal("probe path must be absolute")
	}

	t.Run("file", compareRegistryFiles)

	t.Run("legacy", func(t *testing.T) {
		p := openPair(t, "", false)
		p.auth("audio", "test", "test", "shared")
		p.auth("input", "test", fixtureInputToken, "")
		p.auth("audio", "different", "test", "")
	})

	t.Run("live", func(t *testing.T) {
		cfg := testPhoneConfig(t)
		p := openPair(t, cfg.PhonesFile, true)
		shared := p.auth("audio", cfg.Token, cfg.Token, "shared")
		sharedKeys := p.auth("input", fixtureInputToken, fixtureInputToken, "shared")
		p.same(shared, sharedKeys, true)
		first, a, k, err := issuePhone(&cfg, "Téléphone 🎤", true)
		parityOK(t, err)
		second, b, _, err := issuePhone(&cfg, "Mic only", false)
		parityOK(t, err)
		mic := p.auth("audio", a, cfg.Token, first)
		keys := p.auth("input", k, fixtureInputToken, first)
		keep := p.auth("audio", b, cfg.Token, second)
		p.same(mic, keys, true)
		p.same(mic, keep, false)
		p.auth("input", a, fixtureInputToken, "")
		p.auth("input", b, fixtureInputToken, "")
		p.auth("audio", k, cfg.Token, "")
		p.auth("audio", a[:31], cfg.Token, "")
		parityOK(t, managePhones(cfg.PhonesFile, "name-phone", first, strings.Repeat("語", 64), io.Discard))
		p.same(mic, p.auth("audio", a, cfg.Token, first), true)
		parityOK(t, managePhones(cfg.PhonesFile, "remove-phone", first, "", io.Discard))
		p.valid(mic, false)
		p.valid(keys, false)
		p.valid(keep, true)
		p.valid(shared, true)
		p.auth("audio", a, cfg.Token, "")
		p.auth("input", k, fixtureInputToken, "")
		// Simulate the post-migration file in the temporary fixture only.
		parityOK(t, changePhones(cfg.PhonesFile, func(b *phoneBook) error { b.Shared = false; return nil }))
		p.valid(shared, false)
		p.valid(sharedKeys, false)
		p.valid(keep, true)
		p.auth("audio", cfg.Token, cfg.Token, "")
		p.auth("input", fixtureInputToken, fixtureInputToken, "")
		p.same(keep, p.auth("audio", b, cfg.Token, second), true)
	})

	t.Run("rotation", func(t *testing.T) {
		cfg := testPhoneConfig(t)
		id, a, k, err := issuePhone(&cfg, "Test", true)
		parityOK(t, err)
		p := openPair(t, cfg.PhonesFile, false)
		old := p.auth("audio", a, cfg.Token, id)
		parityOK(t, changePhones(cfg.PhonesFile, func(b *phoneBook) error {
			b.Phones[0].Input = ""
			return nil
		}))
		p.auth("input", k, fixtureInputToken, "")
		p.valid(old, false)
		current := p.auth("audio", a, cfg.Token, id)
		p.same(old, current, false)
		parityOK(t, os.Chmod(cfg.PhonesFile, 0640))
		p.auth("audio", cfg.Token, cfg.Token, "")
		p.valid(current, false)
		parityOK(t, os.Chmod(cfg.PhonesFile, 0600))
		restored := p.auth("audio", a, cfg.Token, id)
		p.same(current, restored, false)
		p.valid(current, false)
	})
}

// Exercise the same open descriptor checks and the same document boundaries
// after startup. A read failure must revoke the previous generation even when
// the very same bytes are restored immediately afterwards.
func compareRegistryFiles(t *testing.T) {
	cfg := testPhoneConfig(t)
	path := cfg.PhonesFile
	id, a, _, err := issuePhone(&cfg, "é", true)
	parityOK(t, err)
	p := openPair(t, path, false)
	good, err := os.ReadFile(path)
	parityOK(t, err)
	const limit = 256 << 10
	doc := strings.TrimSpace(string(good))
	padded := doc + strings.Repeat(" ", limit-len(doc))
	for _, tc := range []struct {
		name, body string
		ok         bool
	}{
		{"canonical", doc, true},
		{"positional book", `[1,true,[]]`, false},
		{"positional phone", fmt.Sprintf(`{"version":1,"shared_enabled":true,"phones":[["%s","Desk","%s",null]]}`, id, phoneHash("audio", a)), false},
		{"exact-size", padded, true},
		{"oversize", padded + " ", false},
		{"empty", "", false},
		{"malformed UTF-8", strings.Replace(doc, "é", "\xff", 1), false},
		{"missing shared policy", `{"version":1,"phones":[]}`, false},
		{"null phones", `{"version":1,"shared_enabled":true,"phones":null}`, false},
		{"unknown key", `{"extra":0,` + doc[1:], false},
		{"trailing data", doc + "{}", false},
		{"invalid version", strings.Replace(doc, `"version":1`, `"version":2`, 1), false},
		{"control in name", strings.Replace(doc, "é", `\u202e`, 1), false},
		{"name too long", strings.Replace(doc, "é", strings.Repeat("語", 65), 1), false},
		{"bad ID", strings.Replace(doc, id, "UPPERCASEINVALID", 1), false},
	} {
		t.Log(tc.name)
		before := p.auth("audio", a, cfg.Token, id)
		parityOK(t, os.WriteFile(path, []byte(tc.body), 0600))
		p.reload(tc.ok)
		p.valid(before, tc.ok)
		parityOK(t, os.WriteFile(path, good, 0600))
		p.reload(true)
		p.same(before, p.auth("audio", a, cfg.Token, id), tc.ok)
	}
	for _, mode := range []os.FileMode{0400, 0644, 0660, 0600} {
		parityOK(t, os.Chmod(path, mode))
		p.reload(mode == 0600)
	}
	dir := filepath.Dir(path)
	parityOK(t, os.Chmod(dir, 0720))
	p.reload(false)
	parityOK(t, os.Chmod(dir, 0700))
	p.reload(true)
	parityOK(t, os.Rename(path, path+".saved"))
	p.reload(false)
	parityOK(t, os.Symlink(path+".saved", path))
	p.reload(false)
	parityOK(t, os.Rename(path+".saved", path))
	p.reload(true)
}

func (p *registryProbe) reload(allowed bool) {
	p.Helper()
	goOK := p.goRegistry.reload() == nil
	want := "error"
	if allowed {
		want = "ok"
	}
	if p.ask("reload") != want || goOK != allowed {
		p.Fatalf("registry reload mismatch (want %t, Go accepted=%t)", allowed, goOK)
	}
}
