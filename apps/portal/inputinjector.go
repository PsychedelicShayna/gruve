package main

import (
	"bufio"
	"bytes"
	"encoding/binary"
	"fmt"
	"io"
	"net"
	"os"
	"os/exec"
	"strconv"
	"strings"
	"sync/atomic"
	"time"
)

// inputInjector owns exactly one xdotool process for its entire input session.
// Only fixed commands, numeric fields and fixed keysyms enter the script parser.
// Uncertain commands and failed children are never restarted or replayed.
type inputInjector struct {
	tool     string
	sess     session
	cmd      *exec.Cmd
	stdin    *os.File
	stdout   *os.File
	output   *bufio.Reader
	text     *os.File
	keyboard *inputKeyboard
	started  bool
	desynced bool // a partial command or missing completion makes further replies ambiguous
	done     chan struct{}
	waitErr  error
	written  func(string) // optional write-count hook for coalescing proof
	closing  atomic.Bool  // set before an intended shutdown so exit is not logged as a crash
}

func (i *inputInjector) start() error {
	if i.started {
		return fmt.Errorf("xdotool session already started")
	}
	i.started = true
	keyboard, err := loadInputKeyboard(i.sess)
	if err != nil {
		return err
	}
	i.keyboard = keyboard
	r, w, err := os.Pipe()
	if err != nil {
		return err
	}
	out, childOut, err := os.Pipe()
	if err != nil {
		r.Close()
		w.Close()
		return err
	}
	cmd := exec.Command(i.tool, "-")
	cmd.Env = append(overlayEnv(os.Environ(), i.sess.env), "LC_ALL=C.UTF-8")
	cmd.Stdin = r
	cmd.Stdout = childOut
	cmd.Stderr = lineLogger("input: xdotool: ")
	err = cmd.Start()
	r.Close()
	childOut.Close()
	if err != nil {
		w.Close()
		out.Close()
		return fmt.Errorf("xdotool start: %w", err)
	}
	i.cmd, i.stdin, i.done = cmd, w, make(chan struct{})
	i.stdout, i.output = out, bufio.NewReaderSize(out, 128)
	closing := &i.closing
	go func() {
		i.waitErr = cmd.Wait()
		if !closing.Load() {
			logf("input: xdotool exited unexpectedly: %v", i.waitErr)
		}
		close(i.done)
	}()
	return nil
}

// lineLogger sends a child's stderr to the journal, one line per entry.
type lineLogger string

func (p lineLogger) Write(b []byte) (int, error) {
	for _, line := range strings.Split(strings.TrimRight(string(b), "\n"), "\n") {
		if line != "" {
			logf("%s%s", string(p), line)
		}
	}
	return len(b), nil
}

func (i *inputInjector) run(args []string) error {
	// A late completion has no request ID. Never let it acknowledge a
	// subsequent release. Cleanup will reap this child and only send ups.
	if i.desynced {
		return fmt.Errorf("xdotool stream out of sync")
	}
	if i.cmd == nil {
		if err := i.start(); err != nil {
			return err
		}
	}
	select {
	case <-i.done:
		return fmt.Errorf("xdotool exited")
	default:
	}
	line := strings.Join(args, " ") + "\n"
	// No phone-supplied string may enter this generated script.
	if err := i.stdin.SetWriteDeadline(time.Now().Add(500 * time.Millisecond)); err != nil {
		return err
	}
	if _, err := i.stdin.WriteString(line); err != nil {
		i.desynced = true
		return fmt.Errorf("xdotool write: %w", err)
	}
	select {
	case <-i.done:
		return fmt.Errorf("xdotool exited: %v", i.waitErr)
	default:
	}
	if i.written != nil {
		i.written(line)
	}
	return nil
}

// UTF8 byte length is a conservative upper bound on typed character count.
// Include scheduling slack without a second Unicode scan or changing key/motion timing.
func inputTextTimeout(bytes int) time.Duration {
	return 3*time.Second + time.Duration(bytes)*20*time.Millisecond
}

// xdotool flushes getmouselocation output after the preceding command finishes.
// The barrier is never echoed or logged, and bounds file reuse and ACTION ordering.
func (i *inputInjector) awaitBarrier(timeout time.Duration) error {
	i.desynced = true
	if err := i.stdout.SetReadDeadline(time.Now().Add(timeout)); err != nil {
		return err
	}
	// Non-shell getmouselocation saves the pointer window on xdotool's stack,
	// redirecting subsequent default-target keys/type away from keyboard focus.
	// --shell only reports coordinates and does not mutate that target stack.
	for _, prefix := range []string{"X=", "Y=", "SCREEN=", "WINDOW="} {
		line, err := i.output.ReadSlice('\n')
		if err != nil || !bytes.HasPrefix(line, []byte(prefix)) {
			return fmt.Errorf("xdotool completion failed")
		}
	}
	i.desynced = false
	return nil
}

func (i *inputInjector) barrier() error {
	if err := i.run([]string{"getmouselocation", "--shell"}); err != nil {
		return err
	}
	return i.awaitBarrier(2 * time.Second)
}

func (i *inputInjector) typeText(text []byte) error {
	if len(text) == 0 {
		return nil
	}
	if i.keyboard != nil && !i.keyboard.allowsText() {
		return fmt.Errorf("release held non-modifier keys before literal text")
	}
	if i.text == nil {
		// A fixed directory and generated basename cannot contain parser metacharacters.
		// CreateTemp creates the session-owned file with mode 0600.
		f, err := os.CreateTemp("/tmp", "voiceportal-input-")
		if err != nil {
			return fmt.Errorf("input text file unavailable")
		}
		i.text = f
	}
	if err := i.text.Truncate(0); err != nil {
		return fmt.Errorf("input text file write failed")
	}
	if n, err := i.text.WriteAt(text, 0); err != nil || n != len(text) {
		return fmt.Errorf("input text file write failed")
	}
	// --terminator keeps getmouselocation out of type's argument list and in
	// the SAME command chain: failed typing cannot falsely acknowledge a barrier.
	// libxdo removes temporary Unicode mappings immediately after keydown.
	// Zero delay races the consumer's lookup against the restored keysym map.
	// A conservative 20ms text-only delay leaves 10ms before mapping restoration.
	// Fixed-key and pointer commands retain their zero-delay dispatch.
	if err := i.run([]string{"type", "--clearmodifiers", "--delay", "20", "--file", i.text.Name(), "--terminator", "VP_TEXT_END", "VP_TEXT_END", "getmouselocation", "--shell"}); err != nil {
		return err
	}
	if err := i.awaitBarrier(inputTextTimeout(len(text))); err != nil {
		return err // retain the file until the child is stopped; never replay
	}
	if err := i.text.Truncate(0); err != nil {
		return fmt.Errorf("input text file clear failed")
	}
	return nil
}

func (i *inputInjector) close() {
	defer func() {
		if i.text != nil {
			name := i.text.Name()
			i.text.Close()
			os.Remove(name)
			i.text = nil
		}
		if i.stdout != nil {
			i.stdout.Close()
		}
	}()
	if i.cmd == nil {
		return
	}
	i.closing.Store(true)
	i.stdin.Close()
	timer := time.NewTimer(2 * time.Second)
	defer timer.Stop()
	select {
	case <-i.done:
	case <-timer.C:
		i.cmd.Process.Kill()
		<-i.done
	}
	i.cmd = nil
	i.closing.Store(false)
}

func inputMotion(q portalRequest) (int, int, bool) {
	x, y := int(int16(binary.BigEndian.Uint16(q.data[:2]))), int(int16(binary.BigEndian.Uint16(q.data[2:4])))
	return x, y, x >= -2048 && x <= 2048 && y >= -2048 && y <= 2048
}

type inputEvent struct {
	q      portalRequest
	status byte
	at     time.Time
}

const inputMotionFrame = 2 * time.Millisecond
const inputEventBuffer = 128

// Sum only consecutive valid relative movements over a short frame. The next
// button, key, or protocol error is retained for the caller, never reordered.
func coalesceInputMotion(first portalRequest, events <-chan inputEvent) ([]string, int, *inputEvent) {
	x, y, _ := inputMotion(first)
	count := 1
	timer := time.NewTimer(inputMotionFrame)
	defer timer.Stop()
	var next *inputEvent
collect:
	for count < inputEventBuffer {
		select {
		case event, ok := <-events:
			if !ok {
				break collect
			}
			dx, dy, valid := inputMotion(event.q)
			if event.status != clipOK || event.q.op != portalMove || !valid {
				next = &event
				break collect
			}
			x += dx
			y += dy
			count++
		case <-timer.C:
			break collect
		}
	}
	return []string{"mousemove_relative", "--", strconv.Itoa(x), strconv.Itoa(y)}, count, next
}

// frameStart notes whether a read reached any byte of the next frame, so a
// close or idle timeout between frames is not mistaken for a malformed frame.
type frameStart struct {
	r       io.Reader
	started bool
	failed  bool
}

func (f *frameStart) Read(p []byte) (int, error) {
	n, err := f.r.Read(p)
	f.started = f.started || n > 0
	f.failed = f.failed || err != nil
	return n, err
}

func readInputEvents(c net.Conn, token [32]byte, events chan<- inputEvent, stop <-chan struct{}, received func(portalRequest, time.Time)) {
	defer close(events)
	idle := 3 * time.Second
	in := frameStart{r: c}
	for {
		c.SetReadDeadline(time.Now().Add(idle))
		in.started, in.failed = false, false
		q, status := readPortal(&in, token)
		if status != clipOK && !in.started && in.failed {
			return // disconnect or idle timeout at a frame boundary; nothing to answer
		}
		idle = 3 * time.Second
		if status == clipOK && q.op == portalText {
			// The phone awaits TEXT completion before sending its next heartbeat.
			idle = inputTextTimeout(len(q.body))
		}
		at := time.Now()
		if received != nil {
			received(q, at)
		}
		select {
		case events <- inputEvent{q, status, at}:
		case <-stop:
			return
		}
		if status != clipOK {
			return
		}
	}
}
