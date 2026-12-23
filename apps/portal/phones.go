package main

import (
	"bytes"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"errors"
	"io"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"syscall"
	"time"
	"unicode"
	"unicode/utf8"
)

const maxPhones = 128

var errPhoneFile = errors.New("cannot use phone registry, check its path, contents and owner-only permissions")
var errNoPhones = errors.New("set phones_file in all upgraded service configs first")

// The registry is private to the service account. Neither verifier is a
// usable network credential. The public ID has a separate domain.
type phoneRecord struct {
	ID    string `json:"id"`
	Name  string `json:"name"`
	Audio string `json:"audio_verifier"`
	Input string `json:"input_verifier,omitempty"`
}
type phoneBook struct {
	Version int           `json:"version"`
	Shared  bool          `json:"shared_enabled"`
	Phones  []phoneRecord `json:"phones"`
}

func phoneHash(domain, secret string) string {
	digest := sha256.Sum256([]byte("voiceportal-phone-" + domain + "-v1:" + secret))
	return hex.EncodeToString(digest[:])
}

func validPhoneName(s string) bool {
	return s != "" && utf8.ValidString(s) && strings.TrimSpace(s) == s && utf8.RuneCountInString(s) <= 64 && strings.IndexFunc(s, func(r rune) bool { return !unicode.IsPrint(r) }) < 0
}
func validPhoneHex(s string, n int) bool {
	if len(s) != n || strings.ToLower(s) != s {
		return false
	}
	_, err := hex.DecodeString(s)
	return err == nil
}
func (b *phoneBook) valid() bool {
	if b.Version != 1 || b.Phones == nil || len(b.Phones) > maxPhones {
		return false
	}
	seen := make(map[string]bool)
	for _, p := range b.Phones {
		if !validPhoneHex(p.ID, 16) || !validPhoneName(p.Name) || !validPhoneHex(p.Audio, 64) || p.Input != "" && !validPhoneHex(p.Input, 64) {
			return false
		}
		for _, field := range []string{p.ID, p.Audio, p.Input} {
			if field != "" && seen[field] {
				return false
			}
			seen[field] = true
		}
	}
	return true
}

func trustedPhonePath(path string) bool {
	if !filepath.IsAbs(path) || filepath.Clean(path) != path {
		return false
	}
	st, err := os.Lstat(filepath.Dir(path))
	return err == nil && st.IsDir() && st.Sys().(*syscall.Stat_t).Uid == uint32(os.Geteuid()) && st.Mode().Perm()&0022 == 0
}

func readPhones(path string) (phoneBook, error) {
	var book phoneBook
	if path == "" {
		return book, errNoPhones
	}
	if !trustedPhonePath(path) {
		return book, errPhoneFile
	}
	f, err := os.OpenFile(path, os.O_RDONLY|syscall.O_NOFOLLOW|syscall.O_NONBLOCK, 0)
	if err != nil {
		return book, errPhoneFile
	}
	defer f.Close()
	st, err := f.Stat()
	if err != nil || !st.Mode().IsRegular() || st.Mode().Perm() != 0600 || st.Sys().(*syscall.Stat_t).Uid != uint32(os.Geteuid()) {
		return book, errPhoneFile
	}
	const limit = 256 << 10
	data, err := io.ReadAll(io.LimitReader(f, limit+1))
	if err != nil || len(data) > limit || !utf8.Valid(data) {
		return book, errPhoneFile
	}
	dec := json.NewDecoder(bytes.NewReader(data))
	dec.DisallowUnknownFields()
	var wire struct {
		*phoneBook
		Shared *bool `json:"shared_enabled"`
	}
	wire.phoneBook = &book
	if dec.Decode(&wire) != nil || wire.Shared == nil || dec.Decode(new(any)) != io.EOF || !book.valid() {
		return phoneBook{}, errPhoneFile
	}
	book.Shared = *wire.Shared
	return book, nil
}

// Lock the directory, not the replaced inode. All pairing processes and
// management commands serialize the read-modify-rename transaction here.
func changePhones(path string, edit func(*phoneBook) error) error {
	if path == "" {
		return errNoPhones
	}
	init := edit == nil
	dir := filepath.Dir(path)
	if init && (!filepath.IsAbs(path) || filepath.Clean(path) != path || os.MkdirAll(dir, 0700) != nil) {
		return errPhoneFile
	}
	if !trustedPhonePath(path) {
		return errPhoneFile
	}
	d, err := os.Open(dir)
	if err != nil {
		return errPhoneFile
	}
	defer d.Close()
	// A stalled writer must not hold a claimed QR offer indefinitely.
	deadline := time.Now().Add(time.Second)
	for {
		err = syscall.Flock(int(d.Fd()), syscall.LOCK_EX|syscall.LOCK_NB)
		if err == nil {
			break
		}
		if err != syscall.EWOULDBLOCK || time.Now().After(deadline) {
			return errPhoneFile
		}
		time.Sleep(5 * time.Millisecond)
	}
	book := phoneBook{Version: 1, Shared: true, Phones: []phoneRecord{}}
	if !init {
		book, err = readPhones(path)
		if err != nil {
			return err
		}
		if err = edit(&book); err != nil {
			return err
		}
		if !book.valid() {
			return errPhoneFile
		}
	}
	f, err := os.CreateTemp(dir, ".phones-*")
	if err != nil {
		return errPhoneFile
	}
	defer os.Remove(f.Name())
	if err = json.NewEncoder(f).Encode(book); err == nil {
		err = f.Sync()
	}
	closeErr := f.Close()
	if err != nil || closeErr != nil {
		return errPhoneFile
	}
	if init {
		err = os.Link(f.Name(), path)
	} else {
		err = os.Rename(f.Name(), path)
	}
	if err != nil || d.Sync() != nil {
		return errPhoneFile
	}
	return nil
}

func issuePhone(cfg *config, name string, input bool) (id, audio, keys string, err error) {
	var raw [21]byte
	rand.Read(raw[:])
	audio = "vp1_" + base64.RawURLEncoding.EncodeToString(raw[:])
	id = phoneHash("id", audio)[:16]
	if name == "" {
		name = "Phone " + id[:6]
	}
	p := phoneRecord{ID: id, Name: name, Audio: phoneHash("audio", audio)}
	if input {
		var secret [16]byte
		rand.Read(secret[:])
		keys = hex.EncodeToString(secret[:])
		p.Input = phoneHash("input", keys)
	}
	if audio == cfg.Token || input && (strings.EqualFold(keys, cfg.InputToken) || strings.EqualFold(keys, cfg.Token)) {
		return "", "", "", errors.New("credential collision, retry pairing")
	}
	err = changePhones(cfg.PhonesFile, func(book *phoneBook) error {
		if len(book.Phones) >= maxPhones {
			return errors.New("phone registry full, remove unused pairings")
		}
		// valid rejects any ID or verifier collision before committing.
		book.Phones = append(book.Phones, p)
		return nil
	})
	if err != nil {
		return "", "", "", err
	}
	return id, audio, keys, nil
}

func managePhones(path, op, id, name string, out io.Writer) error {
	if op == "list-phones" {
		b, err := readPhones(path)
		if err != nil {
			return err
		}
		type item struct {
			ID    string `json:"id"`
			Name  string `json:"name"`
			Input bool   `json:"input"`
		}
		items := make([]item, 0, len(b.Phones))
		for _, p := range b.Phones {
			items = append(items, item{p.ID, p.Name, p.Input != ""})
		}
		return json.NewEncoder(out).Encode(map[string]any{"shared_enabled": b.Shared, "phones": items})
	}
	return changePhones(path, func(b *phoneBook) error {
		if op == "retire-shared" {
			if len(b.Phones) == 0 {
				return errors.New("pair and verify a phone before retiring shared credentials")
			}
			b.Shared = false
			return nil
		}
		i := slices.IndexFunc(b.Phones, func(p phoneRecord) bool { return p.ID == id })
		if i < 0 {
			return errors.New("unknown phone ID, use -list-phones")
		}
		switch op {
		case "name-phone":
			if !validPhoneName(name) {
				return errors.New("choose 1–64 printable characters without surrounding whitespace")
			}
			b.Phones[i].Name = name
		case "remove-phone":
			b.Phones = slices.Delete(b.Phones, i, i+1)
		default:
			return errors.New("unknown phone command")
		}
		return nil
	})
}
