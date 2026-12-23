// gruve-pager shows an agent at work in a terminal window that is directed by
// voice. While the window is hidden, it hands what it hears to another route.
package main

import (
	"bufio"
	"bytes"
	"encoding/json"
	"flag"
	"fmt"
	"io"
	"net"
	"os"
	"os/exec"
	"os/signal"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"syscall"
	"time"
	"unicode"
	"unsafe"

	"github.com/PsychedelicShayna/gruve/converse/pager/acp"
)

const eventCap = 1200

type Stats struct {
	Model  string  `json:"model"`
	Window int     `json:"window"`
	Used   int     `json:"used"`
	In     int     `json:"in"`
	Out    int     `json:"out"`
	Cost   float64 `json:"cost"`
}

type Event struct {
	Type  string          `json:"type"`
	Text  string          `json:"text,omitempty"`
	Tool  *acp.ToolCall   `json:"tool,omitempty"`
	Plan  []acp.PlanEntry `json:"plan,omitempty"`
	Stats *Stats          `json:"stats,omitempty"`
}

type Snapshot struct {
	Events  []Event  `json:"events"`
	Queue   []string `json:"queue"`
	Running bool     `json:"running"`
	Status  string   `json:"status"`
	Stats   Stats    `json:"stats"`
}

type ControlRequest struct {
	Cmd string `json:"cmd"`
}

type Segment struct {
	Label string `json:"label"`
	Text  string `json:"text"`
}

type Server struct {
	socketPath    string
	controlPath   string
	fallbackPath  string
	fallback      net.Conn // Only used by serveInput, which handles one phrase at a time.
	agentArgv     []string
	agentCwd      string
	clientName    string
	alacritty     string
	windowTitle   string
	self          string
	windowPID     int // Only a window that we started ourselves, until it has closed.
	agent         *acp.Client
	session       string
	ended         *bool // Whether this agent has. Each has its own, so one that ends late says nothing about the next.
	events        []Event
	queue         []string
	running       bool
	status        string
	stats         Stats
	subs          map[int]chan Snapshot
	nextSub       int
	mu            sync.Mutex
	publishing    sync.Mutex // held during a broadcast, so that the newest snapshot is also the last to be sent
	turn          sync.Mutex
	lastToolID    string
	lastToolStart int
	tools         map[string]*acp.ToolCall
}

func main() {
	viewer := flag.Bool("viewer", false, "run the terminal viewer")
	socketPath := flag.String("socket", "", "listener JSONL socket to listen on")
	controlPath := flag.String("control-socket", "", "route control socket")
	fallbackPath := flag.String("fallback-socket", "", "fallback route socket")
	argvJSON := flag.String("agent-argv-json", "", "JSON array argv for ACP agent")
	agentCwd := flag.String("agent-cwd", "", "working directory for ACP agent")
	clientName := flag.String("client-name", "gruve", "ACP client name")
	alacritty := flag.String("alacritty", "alacritty", "alacritty executable")
	windowTitle := flag.String("window-title", "GRUVE agent", "viewer window title")
	flag.Parse()

	if *viewer {
		if *controlPath == "" {
			fatalf("--control-socket is required in viewer mode")
		}
		if err := runViewer(*controlPath); err != nil {
			fatalf("%v", err)
		}
		return
	}

	var argv []string
	if err := json.Unmarshal([]byte(*argvJSON), &argv); err != nil || len(argv) == 0 {
		fatalf("--agent-argv-json must be a non-empty JSON string array")
	}
	if *socketPath == "" || *controlPath == "" {
		fatalf("--socket and --control-socket are required")
	}
	self, err := os.Executable()
	if err != nil {
		fatalf("%v", err)
	}
	if *agentCwd == "" {
		home, _ := os.UserHomeDir()
		*agentCwd = home
	}
	s := &Server{
		socketPath:   *socketPath,
		controlPath:  *controlPath,
		fallbackPath: *fallbackPath,
		agentArgv:    argv,
		agentCwd:     *agentCwd,
		clientName:   *clientName,
		alacritty:    *alacritty,
		windowTitle:  *windowTitle,
		self:         self,
		status:       "hidden; fallback active",
		subs:         map[int]chan Snapshot{},
		tools:        map[string]*acp.ToolCall{},
	}
	if err := s.run(); err != nil {
		fatalf("%v", err)
	}
}

func fatalf(format string, args ...any) {
	fmt.Fprintf(os.Stderr, "gruve-pager: "+format+"\n", args...)
	os.Exit(1)
}

func (s *Server) run() error {
	for _, path := range []string{s.socketPath, s.controlPath} {
		if path != "" {
			_ = os.Remove(path)
			if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
				return err
			}
		}
	}

	control, err := net.Listen("unix", s.controlPath)
	if err != nil {
		return fmt.Errorf("control listen: %w", err)
	}
	defer control.Close()
	defer os.Remove(s.controlPath)
	go s.acceptControl(control)

	input, err := net.Listen("unix", s.socketPath)
	if err != nil {
		return fmt.Errorf("input listen: %w", err)
	}
	defer input.Close()
	defer os.Remove(s.socketPath)

	s.emitStatus("ready; say Composer please appear")
	s.broadcast()

	sig := make(chan os.Signal, 2)
	signal.Notify(sig, syscall.SIGTERM, syscall.SIGINT)
	ended := make(chan struct{})
	go func() {
		s.serveInput(input)
		close(ended)
	}()
	select {
	case <-sig: // Also in the middle of a phrase.
		s.shutdown()
	case <-ended:
	}
	return nil
}

// serveInput takes one connection after another, each only once everything before it has been
// handled, also by the other route. `gruve listen` relies on that to know when it can stop them.
func (s *Server) serveInput(input net.Listener) {
	for {
		conn, err := input.Accept()
		if err != nil {
			return
		}
		s.handleInput(conn)
	}
}

func (s *Server) shutdown() {
	s.hideViewer()
	s.mu.Lock()
	agent := s.agent
	s.agent = nil
	s.mu.Unlock()
	if agent != nil {
		agent.Close()
	}
}

func (s *Server) acceptControl(ln net.Listener) {
	for {
		conn, err := ln.Accept()
		if err != nil {
			return
		}
		go s.handleControl(conn)
	}
}

func (s *Server) handleControl(conn net.Conn) {
	dec := json.NewDecoder(conn)
	var req ControlRequest
	if err := dec.Decode(&req); err != nil {
		conn.Close()
		return
	}
	switch strings.ToLower(req.Cmd) {
	case "subscribe":
		s.subscribe(conn)
	case "interrupt":
		s.interrupt()
		conn.Close()
	case "hide":
		s.hideViewer()
		conn.Close()
	default:
		conn.Close()
	}
}

func (s *Server) subscribe(conn net.Conn) {
	defer conn.Close()
	ch, id := s.addSubscriber()
	defer s.removeSubscriber(id)
	enc := json.NewEncoder(conn)
	if err := enc.Encode(s.snapshot()); err != nil {
		return
	}
	for snap := range ch {
		if err := enc.Encode(snap); err != nil {
			return
		}
	}
}

func (s *Server) addSubscriber() (chan Snapshot, int) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.nextSub++
	id := s.nextSub
	ch := make(chan Snapshot, 1)
	s.subs[id] = ch
	return ch, id
}

func (s *Server) removeSubscriber(id int) {
	s.mu.Lock()
	delete(s.subs, id)
	s.mu.Unlock()
}

// broadcast leaves the newest snapshot for every viewer. A slow one misses those in between, never the last.
func (s *Server) broadcast() {
	s.publishing.Lock()
	defer s.publishing.Unlock()
	snap := s.snapshot()
	s.mu.Lock()
	subs := make([]chan Snapshot, 0, len(s.subs))
	for _, ch := range s.subs {
		subs = append(subs, ch)
	}
	s.mu.Unlock()
	for _, ch := range subs {
		keepLatest(ch, snap)
	}
}

func (s *Server) snapshot() Snapshot {
	s.mu.Lock()
	defer s.mu.Unlock()
	events := make([]Event, 0, len(s.events))
	events = append(events, s.events...)
	queue := make([]string, 0, len(s.queue))
	queue = append(queue, s.queue...)
	return Snapshot{
		Events:  events,
		Queue:   queue,
		Running: s.running,
		Status:  s.status,
		Stats:   s.stats,
	}
}

func (s *Server) handleInput(conn net.Conn) {
	defer conn.Close()
	defer s.finishFallback()
	sc := bufio.NewScanner(conn)
	sc.Buffer(make([]byte, 1<<16), 1<<20)
	for sc.Scan() {
		line := strings.TrimSpace(sc.Text())
		if line == "" {
			continue
		}
		text, ok := parseSegment(line)
		if !ok || strings.TrimSpace(text) == "" {
			continue
		}
		s.handleText(text, line)
	}
}

func parseSegment(line string) (string, bool) {
	var seg Segment
	if err := json.Unmarshal([]byte(line), &seg); err != nil {
		return strings.TrimSpace(line), true
	}
	if seg.Label != "" && seg.Label != "speech" {
		return "", false
	}
	return strings.TrimSpace(seg.Text), true
}

func (s *Server) handleText(text, rawLine string) {
	fields := strings.Fields(text)
	if len(fields) == 0 {
		return
	}
	norm := normalizedWords(fields)
	if len(norm) >= 2 && norm[0] == "composer" && norm[1] == "please" {
		s.handleComposerPlease(text, fields, norm)
		return
	}
	if len(norm) > 0 && norm[0] == "composer" {
		s.handleComposer(text, fields, norm)
		return
	}
	if s.viewerVisible() {
		s.enqueue(text)
		return
	}
	s.forwardFallback(rawLine)
}

func (s *Server) handleComposerPlease(text string, fields, norm []string) {
	if hasWord(norm, "disappear") || hasWord(norm, "hide") {
		s.hideViewer()
		return
	}
	if len(norm) >= 3 && (norm[2] == "appear" || norm[2] == "show") {
		s.ensureViewer()
		if len(fields) > 3 {
			s.enqueue(strings.Join(fields[3:], " "))
		}
		return
	}
	if strings.Contains(strings.ToLower(text), "clear context") {
		s.ensureViewer()
		s.clearContext()
		return
	}
	s.ensureViewer()
	if len(fields) > 2 {
		s.enqueue(strings.Join(fields[2:], " "))
	}
}

func (s *Server) handleComposer(text string, fields, norm []string) {
	low := strings.ToLower(text)
	if len(fields) == 2 && norm[0] == "composer" && strings.Contains(strings.ToLower(fields[1]), "execute") {
		s.execute()
		return
	}
	if len(fields) == 2 && norm[0] == "composer" && strings.Contains(strings.ToLower(fields[1]), "interrupt") {
		s.interrupt()
		return
	}
	if strings.HasPrefix(low, "composer") && strings.Contains(low, "clear context") {
		s.clearContext()
		return
	}
	if s.viewerVisible() {
		s.emitStatus("ignored Composer meta command")
		s.broadcast()
		return
	}
	s.forwardFallback(mustJSON(text))
}

func normalizedWords(fields []string) []string {
	out := make([]string, 0, len(fields))
	for _, f := range fields {
		f = strings.TrimFunc(strings.ToLower(f), func(r rune) bool {
			return unicode.IsPunct(r) || unicode.IsSpace(r)
		})
		if f != "" {
			out = append(out, f)
		}
	}
	return out
}

func hasWord(words []string, want string) bool {
	for _, w := range words {
		if w == want {
			return true
		}
	}
	return false
}

func mustJSON(text string) string {
	b, _ := json.Marshal(Segment{Label: "speech", Text: text})
	return string(b)
}

func (s *Server) enqueue(text string) {
	text = strings.TrimSpace(text)
	if text == "" {
		return
	}
	s.mu.Lock()
	s.queue = append(s.queue, text)
	s.status = fmt.Sprintf("queued %d segment(s)", len(s.queue))
	s.mu.Unlock()
	s.broadcast()
}

func (s *Server) execute() {
	if !s.ensureSingleVisibleViewer() {
		s.emitStatus("execute ignored: pager is not visible")
		s.broadcast()
		return
	}
	s.mu.Lock()
	if s.running {
		s.status = "execute ignored: ACP turn is still running"
		s.mu.Unlock()
		s.broadcast()
		return
	}
	if len(s.queue) == 0 {
		s.status = "execute ignored: pending prompt is empty"
		s.mu.Unlock()
		s.broadcast()
		return
	}
	prompt := strings.Join(s.queue, "\n")
	s.queue = nil
	s.running = true
	s.status = "submitted to Composer"
	s.events = nil
	s.lastToolID = ""
	s.lastToolStart = 0
	s.tools = map[string]*acp.ToolCall{}
	s.mu.Unlock()
	s.broadcast()
	go s.runTurn(prompt)
}

func (s *Server) runTurn(prompt string) {
	s.turn.Lock()
	defer s.turn.Unlock()
	if err := s.ensureAgent(); err != nil {
		s.addEvent(Event{Type: "status", Text: "error: " + err.Error()})
		s.finish("error")
		return
	}
	s.mu.Lock()
	st := s.stats
	s.mu.Unlock()
	s.addEvent(Event{Type: "usage", Stats: &st})
	stop, err := s.agent.Prompt(s.session, prompt)
	if err != nil {
		s.addEvent(Event{Type: "status", Text: "error: " + err.Error()})
		stop = "error"
	}
	s.finish(stop)
}

func (s *Server) finish(stop string) {
	s.mu.Lock()
	s.running = false
	if stop == "" || stop == "end_turn" || stop == "idle" {
		s.status = "turn complete"
	} else {
		s.status = "turn ended: " + stop
	}
	s.mu.Unlock()
	s.broadcast()
}

func (s *Server) ensureAgent() error {
	s.mu.Lock()
	ok := s.agent != nil && !*s.ended
	s.mu.Unlock()
	if ok {
		return nil
	}
	ended := new(bool)
	cl, err := acp.Spawn(s.agentArgv, s.agentCwd, os.Stderr, acp.Handlers{
		OnUpdate: func(u acp.Update) {
			if ev, keep := s.toEvent(u); keep {
				s.addEvent(ev)
			}
		},
		OnRequest: func(method string, _ json.RawMessage) (any, *acp.RPCError) {
			s.addEvent(Event{Type: "status", Text: "refused " + method + ", which the agent asked for: GRUVE cannot answer it yet"})
			return nil, nil
		},
		OnExit: func(error) {
			s.mu.Lock()
			*ended = true
			current := s.agent != nil && s.ended == ended
			s.mu.Unlock()
			if current {
				s.addEvent(Event{Type: "status", Text: "agent exited"})
			}
		},
	})
	if err != nil {
		return err
	}
	if err := cl.Initialize(s.clientName, acp.Capabilities{}); err != nil {
		cl.Close()
		return fmt.Errorf("initialize: %w", err)
	}
	session, err := cl.NewSession(s.agentCwd)
	if err != nil {
		cl.Close()
		return fmt.Errorf("session/new: %w", err)
	}
	s.mu.Lock()
	s.agent = cl
	s.session = session
	s.ended = ended
	if model := cl.CurrentModel(); model != "" {
		s.stats.Model = model
	}
	s.stats.Window = cl.Window()
	s.mu.Unlock()
	return nil
}

func (s *Server) toEvent(u acp.Update) (Event, bool) {
	switch u.Kind {
	case "agent_message_chunk":
		if u.Text == "" {
			return Event{}, false
		}
		return Event{Type: "msg", Text: u.Text}, true
	case "agent_thought_chunk":
		if u.Text == "" {
			return Event{}, false
		}
		return Event{Type: "thought", Text: u.Text}, true
	case "tool_call", "tool_call_update":
		if u.Tool == nil {
			return Event{}, false
		}
		return Event{Type: "tool", Tool: u.Tool}, true
	case "plan":
		return Event{Type: "plan", Plan: u.Plan}, true
	case "usage_update":
		if u.Usage == nil {
			return Event{}, false
		}
		s.mu.Lock()
		s.stats.Used = u.Usage.Used
		if u.Usage.Window > 0 {
			s.stats.Window = u.Usage.Window
		}
		if u.Usage.In > 0 {
			s.stats.In = u.Usage.In
		}
		if u.Usage.Out > 0 {
			s.stats.Out = u.Usage.Out
		}
		if u.Usage.Cost > 0 {
			s.stats.Cost = u.Usage.Cost
		}
		st := s.stats
		s.mu.Unlock()
		return Event{Type: "usage", Stats: &st}, true
	}
	return Event{}, false
}

func (s *Server) addEvent(ev Event) {
	s.mu.Lock()
	switch ev.Type {
	case "tool":
		ev.Tool = mergeTool(s.tools[ev.Tool.ID], ev.Tool)
		s.tools[ev.Tool.ID] = ev.Tool
		if ev.Tool.ID != "" && ev.Tool.ID == s.lastToolID && s.lastToolStart <= len(s.events) {
			if s.lastToolStart < len(s.events) {
				s.events[s.lastToolStart] = ev
			} else {
				s.events = append(s.events, ev)
			}
		} else {
			s.lastToolStart = len(s.events)
			s.events = append(s.events, ev)
			s.lastToolID = ev.Tool.ID
		}
	default:
		if ev.Type != "usage" {
			s.lastToolID = ""
		}
		s.events = append(s.events, ev)
	}
	if len(s.events) > eventCap {
		s.events = s.events[len(s.events)-eventCap:]
	}
	s.mu.Unlock()
	s.broadcast()
}

func (s *Server) emitStatus(text string) {
	s.mu.Lock()
	s.status = text
	s.events = append(s.events, Event{Type: "status", Text: text})
	if len(s.events) > eventCap {
		s.events = s.events[len(s.events)-eventCap:]
	}
	s.mu.Unlock()
}

func (s *Server) interrupt() {
	s.mu.Lock()
	running, agent, session := s.running, s.agent, s.session
	s.mu.Unlock()
	if running && agent != nil {
		agent.Cancel(session)
		s.emitStatus("interrupt requested")
	} else {
		s.emitStatus("nothing running to interrupt")
	}
	s.broadcast()
}

func (s *Server) clearContext() {
	s.mu.Lock()
	if s.running {
		s.status = "clear ignored: ACP turn is running"
		s.mu.Unlock()
		s.broadcast()
		return
	}
	agent := s.agent
	s.agent = nil
	s.session = ""
	s.queue = nil
	s.events = nil
	s.stats = Stats{}
	s.status = "context cleared"
	s.mu.Unlock()
	if agent != nil {
		agent.Close()
	}
	s.broadcast()
}

// forwardFallback keeps one connection, so that the other route gets the phrases in order and they
// can wait there while it is busy.
func (s *Server) forwardFallback(line string) {
	if s.fallbackPath == "" {
		s.emitStatus("hidden; ignored speech because no fallback route is configured")
		s.broadcast()
		return
	}
	var err error
	for range 2 { // The second time in case the route has closed the connection since the last phrase.
		if s.fallback == nil {
			if s.fallback, err = net.DialTimeout("unix", s.fallbackPath, 300*time.Millisecond); err != nil {
				s.fallback = nil
				break
			}
		}
		if _, err = io.WriteString(s.fallback, strings.TrimSpace(line)+"\n"); err == nil {
			return
		}
		s.fallback.Close()
		s.fallback = nil
	}
	s.emitStatus("fallback unavailable: " + err.Error())
	s.broadcast()
}

// finishFallback waits until the other route has handled everything it was given. It takes one
// connection after another, so it closes an empty one only after that.
func (s *Server) finishFallback() {
	if s.fallback == nil {
		return
	}
	s.fallback.Close()
	s.fallback = nil
	last, err := net.Dial("unix", s.fallbackPath)
	if err != nil {
		return // It has ended.
	}
	defer last.Close()
	last.(*net.UnixConn).CloseWrite()
	_, _ = io.Copy(io.Discard, last)
}

func (s *Server) ensureViewer() {
	if s.ensureSingleVisibleViewer() {
		s.emitStatus("pager visible")
		s.broadcast()
		return
	}
	cmd := exec.Command(s.alacritty, "--title", s.windowTitle, "-e", s.self, "--viewer", "--control-socket", s.controlPath)
	cmd.Stdin = nil
	cmd.Stdout = nil
	cmd.Stderr = nil
	if err := cmd.Start(); err != nil {
		s.emitStatus("could not start alacritty: " + err.Error())
		s.broadcast()
		return
	}
	s.mu.Lock()
	s.windowPID = cmd.Process.Pid
	s.status = "pager visible"
	s.mu.Unlock()
	go func() {
		cmd.Wait() // Until then a closed window still counts as a living process, so as a visible pager.
		s.mu.Lock()
		if s.windowPID == cmd.Process.Pid {
			s.windowPID = 0
		}
		s.mu.Unlock()
	}()
	s.broadcast()
}

func (s *Server) hideViewer() {
	for _, pid := range s.viewerPIDs() {
		s.terminate(pid)
	}
	s.mu.Lock()
	s.windowPID = 0
	s.status = "pager hidden; fallback active"
	s.mu.Unlock()
	s.broadcast()
}

func (s *Server) viewerVisible() bool {
	return len(s.viewerPIDs()) == 1
}

func (s *Server) ensureSingleVisibleViewer() bool {
	pids := s.viewerPIDs()
	if len(pids) > 1 {
		for _, pid := range pids {
			s.terminate(pid)
		}
		s.mu.Lock()
		s.windowPID = 0
		s.status = "multiple pagers found; closed them, say Composer please appear again"
		s.mu.Unlock()
		s.broadcast()
		return false
	}
	return len(pids) == 1
}

func (s *Server) viewerPIDs() []int {
	out, err := exec.Command("ps", "-u", strconv.Itoa(os.Getuid()), "-o", "pid=,comm=,args=").Output()
	if err != nil {
		s.mu.Lock()
		pid := s.windowPID
		s.mu.Unlock()
		if pidAlive(pid) {
			return []int{pid}
		}
		return nil
	}
	base := filepath.Base(s.alacritty)
	seen := map[int]bool{}
	var pids []int
	for _, line := range strings.Split(string(out), "\n") {
		line = strings.TrimSpace(line)
		if line == "" {
			continue
		}
		parts := strings.Fields(line)
		if len(parts) < 3 {
			continue
		}
		pid, err := strconv.Atoi(parts[0])
		if err != nil || pid == os.Getpid() {
			continue
		}
		comm := parts[1]
		args := strings.Join(parts[2:], " ")
		if comm == base && strings.HasSuffix(args, viewerMark+s.controlPath) && pidAlive(pid) && !seen[pid] {
			seen[pid] = true
			pids = append(pids, pid)
		}
	}
	s.mu.Lock()
	pid := s.windowPID
	s.mu.Unlock()
	if pidAlive(pid) && !seen[pid] {
		pids = append(pids, pid)
	}
	return pids
}

func pidAlive(pid int) bool {
	return pid > 1 && kill(pid, 0) == nil
}

var kill = syscall.Kill // Tests put a recorder here.

const viewerMark = "--viewer --control-socket " // How ensureViewer ends its command, before the path.

// terminate asks a viewer that viewerPIDs has found to end, and the group it may lead.
// To the system, 0, 1 and negative numbers mean many processes, up to all of this user's.
func (s *Server) terminate(pid int) {
	if pid <= 1 || pid == os.Getpid() || pid == syscall.Getpgrp() {
		return
	}
	viewer, err := os.FindProcess(pid) // From here on it means this process, whoever gets the number next.
	if err != nil {
		return
	}
	defer viewer.Release()
	command, _ := os.ReadFile(fmt.Sprintf("/proc/%d/cmdline", pid))
	if !strings.HasSuffix(strings.ReplaceAll(string(command), "\x00", " "), viewerMark+s.controlPath+" ") {
		return // It has closed since.
	}
	_ = kill(-pid, syscall.SIGTERM)
	_ = viewer.Signal(syscall.SIGTERM)
}

// keepLatest puts snap in place of one that was not taken yet. Only one may run at a time for a
// channel, so there is room after that, whether the old one was taken here or by the reader in the meantime.
func keepLatest(updates chan Snapshot, snap Snapshot) {
	select {
	case <-updates:
	default:
	}
	updates <- snap
}

func runViewer(controlPath string) error {
	conn, err := net.Dial("unix", controlPath)
	if err != nil {
		return err
	}
	if err := json.NewEncoder(conn).Encode(ControlRequest{Cmd: "subscribe"}); err != nil {
		conn.Close()
		return err
	}
	fd := int(os.Stdin.Fd())
	orig, err := enterRaw(fd)
	if err != nil {
		conn.Close()
		return err
	}
	os.Stdout.WriteString("\x1b[?1049h\x1b[?25l")
	restore := func() {
		os.Stdout.WriteString("\x1b[?25h\x1b[?1049l")
		tcset(fd, orig)
	}
	defer restore()
	defer conn.Close()

	updates := make(chan Snapshot, 1)
	done := make(chan struct{})
	var stopOnce sync.Once
	stop := func() {
		stopOnce.Do(func() { close(done) })
	}
	go func() {
		defer stop()
		dec := json.NewDecoder(conn)
		for {
			var snap Snapshot
			if err := dec.Decode(&snap); err != nil {
				return
			}
			keepLatest(updates, snap)
		}
	}()

	screen := &ViewerScreen{controlPath: controlPath}
	screen.rows, screen.cols = winSize(fd)
	redraw := make(chan struct{}, 1)
	ping := func() {
		select {
		case redraw <- struct{}{}:
		default:
		}
	}

	sig := make(chan os.Signal, 1)
	signal.Notify(sig, syscall.SIGWINCH, syscall.SIGTERM, syscall.SIGHUP)
	go func() {
		for s := range sig {
			if s == syscall.SIGWINCH {
				screen.rows, screen.cols = winSize(fd)
				ping()
				continue
			}
			restore()
			os.Exit(0)
		}
	}()

	go func() {
		buf := make([]byte, 16)
		for {
			n, err := os.Stdin.Read(buf)
			if err != nil || n == 0 {
				stop()
				return
			}
			b := buf[:n]
			switch {
			case n == 1 && (b[0] == 0x1b || b[0] == 'q'):
				stop()
				return
			case n == 1 && b[0] == 0x03:
				sendControl(controlPath, "interrupt")
			case n == 1 && b[0] == 'j':
				screen.scrollBy(-1)
			case n == 1 && b[0] == 'k':
				screen.scrollBy(1)
			case n == 1 && b[0] == 'g':
				screen.scrollBy(1 << 30)
			case n == 1 && b[0] == 'G':
				screen.scrollBy(-(1 << 30))
			case n >= 3 && b[0] == 0x1b && b[1] == '[':
				switch b[2] {
				case 'A':
					screen.scrollBy(1)
				case 'B':
					screen.scrollBy(-1)
				case '5':
					screen.scrollBy(screen.page())
				case '6':
					screen.scrollBy(-screen.page())
				}
			}
			ping()
		}
	}()

	screen.paint()
	for {
		select {
		case snap := <-updates:
			screen.setSnapshot(snap)
			screen.paint()
		case <-redraw:
			screen.paint()
		case <-done:
			sendControl(controlPath, "hide")
			return nil
		}
	}
}

func sendControl(controlPath, cmd string) {
	conn, err := net.Dial("unix", controlPath)
	if err != nil {
		return
	}
	defer conn.Close()
	_ = json.NewEncoder(conn).Encode(ControlRequest{Cmd: cmd})
}

type ViewerScreen struct {
	controlPath string
	snap        Snapshot
	scroll      int
	rows, cols  int
	mu          sync.Mutex
}

func (v *ViewerScreen) setSnapshot(s Snapshot) {
	v.mu.Lock()
	v.snap = s
	v.mu.Unlock()
}

func (v *ViewerScreen) scrollBy(delta int) {
	v.mu.Lock()
	v.scroll += delta
	if v.scroll < 0 {
		v.scroll = 0
	}
	v.mu.Unlock()
}

func (v *ViewerScreen) page() int {
	v.mu.Lock()
	defer v.mu.Unlock()
	return max(1, v.rows-8)
}

func (v *ViewerScreen) paint() {
	v.mu.Lock()
	defer v.mu.Unlock()
	rows, cols := v.rows, v.cols
	if rows < 10 {
		rows = 10
	}
	queueHeight := 4 + min(6, max(1, len(v.snap.Queue)))
	if queueHeight > rows/2 {
		queueHeight = rows / 2
	}
	eventHeight := rows - queueHeight - 1
	lines := v.eventLines()
	maxScroll := len(lines) - eventHeight
	if maxScroll < 0 {
		maxScroll = 0
	}
	if v.scroll > maxScroll {
		v.scroll = maxScroll
	}
	start := len(lines) - eventHeight - v.scroll
	if start < 0 {
		start = 0
	}
	end := min(len(lines), start+eventHeight)

	var b bytes.Buffer
	b.WriteString("\x1b[H")
	row := 0
	for i := start; i < end; i++ {
		b.WriteString("\x1b[K")
		b.WriteString(clip(lines[i], cols))
		b.WriteString("\r\n")
		row++
	}
	for ; row < eventHeight; row++ {
		b.WriteString("\x1b[K\r\n")
	}
	b.WriteString("\x1b[K")
	b.WriteString(strings.Repeat("-", max(0, cols-1)))
	b.WriteString("\r\n")
	for _, q := range v.queueLines(queueHeight - 2) {
		b.WriteString("\x1b[K")
		b.WriteString(clip(q, cols))
		b.WriteString("\r\n")
	}
	for row := len(v.queueLines(queueHeight - 2)); row < queueHeight-2; row++ {
		b.WriteString("\x1b[K\r\n")
	}
	b.WriteString(fmt.Sprintf("\x1b[%d;1H\x1b[K\x1b[7m", rows))
	b.WriteString(clip(v.statusLine(), cols))
	b.WriteString("\x1b[0m")
	os.Stdout.Write(b.Bytes())
}

func (v *ViewerScreen) eventLines() []string {
	var lines []string
	if len(v.snap.Events) == 0 {
		lines = append(lines,
			"Composer Please",
			"",
			"Say ordinary text to add it to the pending prompt below.",
			"Say 'Composer execute' to submit.",
			"Say 'Composer interrupt' to cancel a running turn.",
			"Say 'Composer please disappear' to close this pager.",
		)
		return lines
	}
	tools := map[string]*acp.ToolCall{}
	for _, ev := range v.snap.Events {
		switch ev.Type {
		case "msg":
			if len(lines) == 0 {
				lines = append(lines, ev.Text)
			} else if strings.HasSuffix(ev.Text, "\n") {
				lines = append(lines, strings.Split(strings.TrimRight(ev.Text, "\n"), "\n")...)
			} else {
				parts := strings.Split(ev.Text, "\n")
				lines[len(lines)-1] += parts[0]
				if len(parts) > 1 {
					lines = append(lines, parts[1:]...)
				}
			}
		case "thought":
			// Keep thoughts hidden in the compact pager.
		case "tool":
			merged := mergeTool(tools[ev.Tool.ID], ev.Tool)
			tools[ev.Tool.ID] = merged
			lines = append(lines, formatTool(merged)...)
		case "plan":
			lines = append(lines, formatPlan(ev.Plan)...)
		case "status":
			if ev.Text != "" {
				lines = append(lines, "-- "+ev.Text)
			}
		}
	}
	if len(lines) == 0 {
		lines = append(lines, "(waiting)")
	}
	return lines
}

func (v *ViewerScreen) queueLines(limit int) []string {
	lines := []string{fmt.Sprintf("pending prompt: %d segment(s)", len(v.snap.Queue))}
	if len(v.snap.Queue) == 0 {
		lines = append(lines, "  (empty)")
		return lines
	}
	start := max(0, len(v.snap.Queue)-(limit-1))
	for i := start; i < len(v.snap.Queue); i++ {
		lines = append(lines, fmt.Sprintf("  %02d. %s", i+1, v.snap.Queue[i]))
	}
	return lines
}

func (v *ViewerScreen) statusLine() string {
	live := "idle"
	if v.snap.Running {
		live = "running"
	}
	stats := formatStats(&v.snap.Stats)
	if stats != "" {
		stats = " | " + stats
	}
	return fmt.Sprintf("%s | %s%s | j/k scroll | Esc/q close | ^C interrupt", live, v.snap.Status, stats)
}

func mergeTool(prev, upd *acp.ToolCall) *acp.ToolCall {
	if upd == nil {
		return prev
	}
	if prev == nil {
		cp := *upd
		return &cp
	}
	m := *prev
	if upd.Title != "" {
		m.Title = upd.Title
	}
	if upd.Kind != "" {
		m.Kind = upd.Kind
	}
	if upd.Status != "" {
		m.Status = upd.Status
	}
	if len(upd.RawInput) > 0 && string(upd.RawInput) != "null" {
		m.RawInput = upd.RawInput
	}
	if len(upd.Content) > 0 {
		m.Content = upd.Content
	}
	return &m
}

func formatTool(t *acp.ToolCall) []string {
	if t == nil {
		return nil
	}
	head := "> " + firstNonEmpty(t.Title, t.Kind, "tool")
	if t.Kind != "" && t.Kind != t.Title {
		head += " [" + t.Kind + "]"
	}
	if t.Status != "" {
		head += " | " + t.Status
	}
	lines := []string{head}
	if cmd := toolInput(t.RawInput); cmd != "" {
		lines = append(lines, "    $ "+cmd)
	}
	for _, c := range t.Content {
		switch {
		case c.Diff != nil:
			lines = append(lines, "    +/- "+c.Diff.Path)
		case c.Terminal != "":
			lines = append(lines, "    [terminal "+c.Terminal+"]")
		case strings.TrimSpace(c.Text) != "":
			for _, tl := range strings.Split(strings.TrimRight(c.Text, "\n"), "\n") {
				lines = append(lines, "    "+tl)
			}
		}
	}
	return lines
}

func formatPlan(entries []acp.PlanEntry) []string {
	out := []string{"> plan"}
	for _, e := range entries {
		out = append(out, "    - ["+firstNonEmpty(e.Status, "pending")+"] "+e.Content)
	}
	return out
}

func formatStats(s *Stats) string {
	if s == nil {
		return ""
	}
	ctx := ""
	if s.Window > 0 {
		ctx = fmt.Sprintf("ctx %s/%s left", human(s.Window-s.Used), human(s.Window))
	} else if s.Used > 0 {
		ctx = "used " + human(s.Used)
	}
	ioText := ""
	if s.In > 0 || s.Out > 0 {
		ioText = fmt.Sprintf(" in %s out %s", human(s.In), human(s.Out))
	}
	model := s.Model
	if model == "" {
		model = "?"
	}
	return strings.TrimSpace(fmt.Sprintf("%s%s %s", ctx, ioText, model))
}

func toolInput(raw json.RawMessage) string {
	if len(raw) == 0 || string(raw) == "null" {
		return ""
	}
	var m map[string]any
	if json.Unmarshal(raw, &m) == nil {
		for _, key := range []string{"command", "cmd", "script"} {
			if v, ok := m[key].(string); ok && v != "" {
				return oneLine(v)
			}
		}
	}
	return oneLine(string(raw))
}

func oneLine(s string) string {
	s = strings.Join(strings.Fields(s), " ")
	if len(s) > 200 {
		return s[:197] + "..."
	}
	return s
}

func firstNonEmpty(values ...string) string {
	for _, v := range values {
		if v != "" {
			return v
		}
	}
	return ""
}

func human(n int) string {
	switch {
	case n < 0:
		return "0"
	case n < 1000:
		return fmt.Sprintf("%d", n)
	case n < 1000000:
		return fmt.Sprintf("%.1fk", float64(n)/1000)
	default:
		return fmt.Sprintf("%.1fM", float64(n)/1000000)
	}
}

func enterRaw(fd int) (*syscall.Termios, error) {
	t, err := tcget(fd)
	if err != nil {
		return nil, err
	}
	orig := *t
	t.Iflag &^= syscall.IXON | syscall.ICRNL | syscall.BRKINT | syscall.INPCK | syscall.ISTRIP
	t.Lflag &^= syscall.ICANON | syscall.ECHO | syscall.ISIG | syscall.IEXTEN
	t.Oflag &^= syscall.OPOST
	t.Cc[syscall.VMIN] = 1
	t.Cc[syscall.VTIME] = 0
	if err := tcset(fd, t); err != nil {
		return nil, err
	}
	return &orig, nil
}

func tcget(fd int) (*syscall.Termios, error) {
	var t syscall.Termios
	if err := ioctl(fd, syscall.TCGETS, unsafe.Pointer(&t)); err != nil {
		return nil, err
	}
	return &t, nil
}

func tcset(fd int, t *syscall.Termios) error {
	return ioctl(fd, syscall.TCSETS, unsafe.Pointer(t))
}

func winSize(fd int) (int, int) {
	var w struct{ Row, Col, X, Y uint16 }
	if ioctl(fd, syscall.TIOCGWINSZ, unsafe.Pointer(&w)) != nil || w.Row == 0 {
		return 24, 80
	}
	return int(w.Row), int(w.Col)
}

func ioctl(fd int, req uint, arg unsafe.Pointer) error {
	_, _, e := syscall.Syscall(syscall.SYS_IOCTL, uintptr(fd), uintptr(req), uintptr(arg))
	if e != 0 {
		return e
	}
	return nil
}

func clip(s string, n int) string {
	if n <= 0 {
		return ""
	}
	r := []rune(s)
	if len(r) <= n {
		return s
	}
	if n == 1 {
		return "."
	}
	return string(r[:n-1]) + "."
}

func min(a, b int) int {
	if a < b {
		return a
	}
	return b
}

func max(a, b int) int {
	if a > b {
		return a
	}
	return b
}
