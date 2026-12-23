package main

import (
	"context"
	"crypto/subtle"
	"os"
	"path/filepath"
	"sync"
	"syscall"
	"time"
)

// A permit lives for one credential generation. Nil denotes a server with
// no phones_file configured. An unreadable configured file has zero permits.
type phonePermit struct {
	audio, input string
	ctx          context.Context
	revoke       context.CancelFunc
}

func (p *phonePermit) valid() bool { return p == nil || p.ctx.Err() == nil }
func (p *phonePermit) context() context.Context {
	if p == nil {
		return context.Background()
	}
	return p.ctx
}

type phoneRegistry struct {
	path   string
	mu     sync.Mutex
	active map[string]*phonePermit
	purge  func()
	failed bool
}

// Keep the same permit on rename. Removal, retirement or an unreadable
// registry cancels every affected live session, even across file replacement.
func (r *phoneRegistry) reload() error {
	r.mu.Lock()
	defer r.mu.Unlock()
	book, err := readPhones(r.path)
	if r.failed != (err != nil) {
		r.failed = err != nil
		if r.failed {
			logf("phone registry unavailable, denying access")
		} else {
			logf("phone registry available again")
		}
	}
	next := make(map[string]*phonePermit)
	keep := func(id, audio, input string) {
		p := r.active[id]
		if p == nil || p.audio != audio || p.input != input {
			ctx, cancel := context.WithCancel(context.Background())
			p = &phonePermit{audio, input, ctx, cancel}
		}
		next[id] = p
	}
	if err == nil {
		if book.Shared {
			keep("", "", "")
		}
		for _, p := range book.Phones {
			keep(p.ID, p.Audio, p.Input)
		}
	}
	changed := false
	for id, p := range r.active {
		if next[id] != p {
			p.revoke()
			changed = true
		}
	}
	r.active = next
	if changed && r.purge != nil {
		r.purge()
	}
	return err
}

func (r *phoneRegistry) authorize(token, shared [tokenLen]byte, input bool) (*phonePermit, bool) {
	legacy := subtle.ConstantTimeCompare(token[:], shared[:]) == 1
	if r == nil {
		return nil, legacy
	}
	// New TLS requests see durable edits immediately, including the very
	// first connection from a freshly paired phone. Audio has no file I/O.
	if r.reload() != nil {
		return nil, false
	}
	r.mu.Lock()
	defer r.mu.Unlock()
	if legacy {
		p := r.active[""]
		return p, p != nil
	}
	domain := "audio"
	if input {
		domain = "input"
	}
	hash := phoneHash(domain, string(token[:]))
	for _, p := range r.active {
		verifier := p.audio
		if input {
			verifier = p.input
		}
		if subtle.ConstantTimeCompare([]byte(hash), []byte(verifier)) == 1 {
			return p, true
		}
	}
	return nil, false
}

// Watch the directory for atomic replacements. Re-read on a short timer as
// well, including after watch loss or when inotify is unavailable.
func watchPhones(path string, purge func()) (*phoneRegistry, func(), error) {
	if path == "" {
		return nil, func() {}, nil
	}
	r := &phoneRegistry{path: path, purge: purge}
	if err := r.reload(); err != nil {
		return nil, nil, err
	}
	done := make(chan struct{})
	wake := make(chan struct{}, 1)
	var wg sync.WaitGroup
	var watch *os.File
	if fd, err := syscall.InotifyInit1(syscall.IN_NONBLOCK | syscall.IN_CLOEXEC); err == nil {
		watch = os.NewFile(uintptr(fd), "phone-registry")
		_, err = syscall.InotifyAddWatch(fd, filepath.Dir(path), syscall.IN_ATTRIB|syscall.IN_MOVED_TO|syscall.IN_MOVED_FROM|syscall.IN_DELETE|syscall.IN_CLOSE_WRITE|syscall.IN_DELETE_SELF|syscall.IN_MOVE_SELF)
		if err == nil {
			wg.Go(func() {
				buf := make([]byte, 4096)
				for {
					if _, err := watch.Read(buf); err != nil {
						return
					}
					select {
					case wake <- struct{}{}:
					default:
					}
				}
			})
		}
	}
	wg.Go(func() {
		ticker := time.NewTicker(250 * time.Millisecond)
		defer ticker.Stop()
		for {
			select {
			case <-done:
				return
			case <-wake:
			case <-ticker.C:
			}
			r.reload()
		}
	})
	return r, func() {
		close(done)
		if watch != nil {
			watch.Close()
		}
		wg.Wait()
	}, nil
}
