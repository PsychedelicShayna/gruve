package main

import (
	"bytes"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"
)

func testPhoneConfig(t *testing.T) config {
	t.Helper()
	cfg := defaultConfig()
	cfg.Token = "synthetic-shared"
	cfg.PhonesFile = filepath.Join(t.TempDir(), "private", "phones.json")
	if err := changePhones(cfg.PhonesFile, nil); err != nil {
		t.Fatal(err)
	}
	return cfg
}
func TestAndroidPhoneID(t *testing.T) {
	if phoneHash("id", "vp1_abcdefghijklmnopqrstuvwxyz01")[:16] != "e5d551ce18b903a5" {
		t.Fatal("phone ID differs from Android")
	}
}

func TestPhoneRegistryLifecycle(t *testing.T) {
	cfg := testPhoneConfig(t)
	path := cfg.PhonesFile
	if changePhones(path, nil) == nil {
		t.Fatal("overwrote existing registry")
	}
	if managePhones(path, "retire-shared", "", "", io.Discard) == nil {
		t.Fatal("retired without migration path")
	}
	id, audio, input, err := issuePhone(&cfg, "Blue", true)
	if err != nil {
		t.Fatal(err)
	}
	raw, err := base64.RawURLEncoding.DecodeString(strings.TrimPrefix(audio, "vp1_"))
	if err != nil || len(raw) != 21 || len(audio) != 32 || !validPhoneHex(input, 32) || id != phoneHash("id", audio)[:16] {
		t.Fatal("wrong generated format")
	}
	data, err := os.ReadFile(path)
	if err != nil || bytes.Contains(data, []byte(audio)) || bytes.Contains(data, []byte(input)) {
		t.Fatal("stored bearer")
	}
	if err := managePhones(path, "name-phone", id, "Téléphone", io.Discard); err != nil {
		t.Fatal(err)
	}
	for _, bad := range []string{"", " padding", "a\x1b[2J", "a\u202eb", strings.Repeat("x", 65)} {
		if managePhones(path, "name-phone", id, bad, io.Discard) == nil {
			t.Fatal("unsafe phone name")
		}
	}
	if err := managePhones(path, "retire-shared", "", "", io.Discard); err != nil {
		t.Fatal(err)
	}
	var out bytes.Buffer
	if err := managePhones(path, "list-phones", "", "", &out); err != nil {
		t.Fatal(err)
	}
	var output map[string]any
	if json.Unmarshal(out.Bytes(), &output) != nil || len(output) != 2 || output["shared_enabled"] != false {
		t.Fatal("invalid listing")
	}
	phone := output["phones"].([]any)[0].(map[string]any)
	if len(phone) != 3 || phone["id"] != id || phone["name"] != "Téléphone" || phone["input"] != true {
		t.Fatal("invalid phone summary")
	}
	if err := managePhones(path, "remove-phone", id, "", io.Discard); err != nil {
		t.Fatal(err)
	}
	b, err := readPhones(path)
	if err != nil || b.Shared || len(b.Phones) != 0 {
		t.Fatal("retirement did not persist")
	}
}
func TestPhoneRegistryConcurrentEdits(t *testing.T) {
	cfg := testPhoneConfig(t)
	var wg sync.WaitGroup
	for i := range 12 {
		wg.Go(func() {
			_, _, keys, err := issuePhone(&cfg, fmt.Sprintf("Test %d", i), false)
			if err != nil || keys != "" {
				t.Error("issuance failed")
			}
		})
	}
	wg.Wait()
	b, err := readPhones(cfg.PhonesFile)
	if err != nil || len(b.Phones) != 12 {
		t.Fatal("lost concurrent changes")
	}
	err = changePhones(cfg.PhonesFile, func(b *phoneBook) error {
		b.Phones[1].ID = b.Phones[0].ID
		return nil
	})
	if err == nil {
		t.Fatal("duplicate phone ID")
	}
	if b, err = readPhones(cfg.PhonesFile); err != nil || len(b.Phones) != 12 {
		t.Fatal("invalid edit corrupted registry")
	}
}
func TestPhoneRegistryRefusesUnsafeFiles(t *testing.T) {
	cfg := testPhoneConfig(t)
	path := cfg.PhonesFile
	for _, mode := range []os.FileMode{0644, 0660} {
		if err := os.Chmod(path, mode); err != nil {
			t.Fatal(err)
		}
		if _, err := readPhones(path); err == nil {
			t.Fatal("read exposed registry")
		}
	}
	if err := os.Chmod(path, 0600); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(path, path+".link"); err != nil {
		t.Fatal(err)
	}
	if _, err := readPhones(path + ".link"); err == nil {
		t.Fatal("read symlink")
	}
	for _, body := range []string{"", "{}", `{"version":1,"phones":[]}`, `{"version":1,"phones":[],"shared_enabled":null}`, `{"version":1,"shared_enabled":true,"phones":null}`, `{"version":1,"shared_enabled":true,"phones":[]}{}`} {
		if err := os.WriteFile(path, []byte(body), 0600); err != nil {
			t.Fatal(err)
		}
		if _, _, _, err := issuePhone(&cfg, "", true); err == nil {
			t.Fatal("silently replaced broken registry")
		}
	}
}
