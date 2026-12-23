package main

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"sync"
	"time"
)

const sourceDemandTimeout = 5 * time.Second

var (
	errSourceDemandUninitialized = errors.New("PipeWire source demand monitor is not initialized")
	errSourceDemandClosed        = errors.New("PipeWire source demand monitor is closed")
)

// sourceDemand follows the source node itself, not PulseAudio source-output
// listings: native PipeWire consumers also make that node run. Only known idle
// and suspended states mean no demand; missing nodes and monitor failures are
// audio errors, never evidence that there is no consumer.
//
// All decoding and error construction happens on monitor updates. hasDemand
// only reads cached state, without allocating or launching per-frame commands.
type sourceDemand struct {
	mu         sync.Mutex
	name       string
	id         uint32
	found      bool
	demanded   bool
	nodeErr    error
	missingErr error
	unknownErr error
	err        error
	changed    chan struct{}

	cmd      *exec.Cmd
	stdout   io.ReadCloser
	done     chan struct{}
	stopOnce sync.Once
}

type sourceNodeUpdate struct {
	ID   uint32          `json:"id"`
	Type string          `json:"type"`
	Info json.RawMessage `json:"info"`
}

type sourceNodeInfo struct {
	State json.RawMessage            `json:"state"`
	Error string                     `json:"error"`
	Props map[string]json.RawMessage `json:"props"`
}

func newSourceDemand(name string) *sourceDemand {
	missing := fmt.Errorf("PipeWire source %q is missing", name)
	return &sourceDemand{
		name:       name,
		nodeErr:    missing,
		missingErr: missing,
		unknownErr: fmt.Errorf("PipeWire source %q has no known node state", name),
		changed:    make(chan struct{}, 1),
	}
}

func openSourceDemand(name string) (*sourceDemand, error) {
	d := newSourceDemand(name)
	d.cmd = exec.Command("pw-dump", "--monitor", "--no-colors")
	d.cmd.Stderr = os.Stderr
	stdout, err := d.cmd.StdoutPipe()
	if err != nil {
		return nil, fmt.Errorf("open pw-dump monitor: %w", err)
	}
	d.stdout = stdout
	if err := d.cmd.Start(); err != nil {
		stdout.Close()
		return nil, fmt.Errorf("start pw-dump monitor: %w", err)
	}
	d.done = make(chan struct{})
	go func() {
		d.readUpdates(stdout)
		// EOF is a failure even after a clean exit: future node changes would
		// otherwise leave stale demand cached forever. On malformed output,
		// kill the still-running monitor as well, then always reap it.
		_ = d.cmd.Process.Kill()
		_ = stdout.Close()
		_ = d.cmd.Wait()
		close(d.done)
	}()

	timer := time.NewTimer(sourceDemandTimeout)
	defer timer.Stop()
	for {
		d.mu.Lock()
		found, nodeErr, monitorErr := d.found, d.nodeErr, d.err
		d.mu.Unlock()
		if monitorErr != nil {
			d.close()
			return nil, monitorErr
		}
		if found {
			if nodeErr != nil {
				d.close()
				return nil, nodeErr
			}
			return d, nil
		}
		select {
		case <-d.changed:
		case <-timer.C:
			d.close()
			return nil, fmt.Errorf("pw-dump did not observe source %q within %s", name, sourceDemandTimeout)
		}
	}
}

func (d *sourceDemand) hasDemand() (bool, error) {
	d.mu.Lock()
	defer d.mu.Unlock()
	if d.err != nil {
		return false, d.err
	}
	if d.nodeErr != nil {
		return false, d.nodeErr
	}
	return d.demanded, nil
}

func (d *sourceDemand) notify() {
	select {
	case d.changed <- struct{}{}:
	default:
	}
}

func (d *sourceDemand) fail(err error) {
	d.mu.Lock()
	if d.err == nil {
		d.err = err
	}
	d.notify()
	d.mu.Unlock()
}

func (d *sourceDemand) readUpdates(r io.Reader) {
	decoder := json.NewDecoder(r)
	for {
		if err := d.readUpdate(decoder); err != nil {
			d.fail(fmt.Errorf("pw-dump monitor: %w", err))
			return
		}
	}
}

// pw-dump emits successive JSON arrays, not one enclosing array or one object
// per line. Decode complete batches so a partial write cannot change state.
func (d *sourceDemand) readUpdate(decoder *json.Decoder) error {
	var updates []sourceNodeUpdate
	if err := decoder.Decode(&updates); err != nil {
		return err
	}
	if updates == nil {
		return errors.New("pw-dump monitor update is not an array")
	}
	d.mu.Lock()
	defer d.mu.Unlock()
	for _, update := range updates {
		if err := d.apply(update); err != nil {
			return err
		}
	}
	d.notify()
	return nil
}

// apply runs under mu. State-only and props-only deltas retain the source's
// identity by ID; absent properties must not erase its previously known name.
func (d *sourceDemand) apply(update sourceNodeUpdate) error {
	matched := d.found && update.ID == d.id
	if bytes.Equal(bytes.TrimSpace(update.Info), []byte("null")) {
		if matched {
			d.forgetNode()
		}
		return nil
	}
	if update.Type != "PipeWire:Interface:Node" && (update.Type != "" || !matched) {
		if matched {
			d.forgetNode()
		}
		return nil
	}
	if len(update.Info) == 0 {
		return nil
	}
	var info sourceNodeInfo
	if err := json.Unmarshal(update.Info, &info); err != nil {
		return fmt.Errorf("decode PipeWire node %d: %w", update.ID, err)
	}
	if rawName, ok := info.Props["node.name"]; ok {
		var name string
		if err := json.Unmarshal(rawName, &name); err != nil {
			return fmt.Errorf("decode PipeWire node %d name: %w", update.ID, err)
		}
		if name != d.name {
			if matched {
				d.forgetNode()
			}
			return nil
		}
		if !matched {
			d.id = update.ID
			d.found = true
			d.demanded = false
			d.nodeErr = d.unknownErr
		}
	} else if !matched {
		return nil
	}
	if len(info.State) != 0 {
		var state string
		if err := json.Unmarshal(info.State, &state); err != nil {
			return fmt.Errorf("decode PipeWire node %d state: %w", update.ID, err)
		}
		d.demanded = false
		d.nodeErr = nil
		switch state {
		case "running":
			d.demanded = true
		case "idle", "suspended":
		default:
			d.nodeErr = fmt.Errorf("PipeWire source %q node %d state %q: %s", d.name, d.id, state, info.Error)
		}
	}
	return nil
}

func (d *sourceDemand) forgetNode() {
	d.found = false
	d.demanded = false
	d.nodeErr = d.missingErr
}

func (d *sourceDemand) close() {
	d.stopOnce.Do(func() {
		d.fail(errSourceDemandClosed)
		// SIGKILL and closing our read end unblock both a silent child and
		// the JSON decoder; Wait is owned by the monitor goroutine only.
		_ = d.cmd.Process.Kill()
		_ = d.stdout.Close()
	})
	<-d.done
}
