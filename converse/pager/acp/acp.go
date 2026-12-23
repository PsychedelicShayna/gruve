// Package acp is a minimal Agent Client Protocol (ACP v1) client.
//
// It owns three things and nothing else: a child agent process, newline
// delimited JSON-RPC framing over its stdio, and request/response
// correlation. Everything semantic above the wire — what a prompt means, who
// approves a tool, where output goes — is the caller's concern, supplied
// through callbacks. There is deliberately no mention of any particular host
// application here; this file should read the same dropped into any project
// that needs to drive an ACP agent.
package acp

import (
	"bufio"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"os/exec"
	"sync"
	"time"
)

// ProtocolVersion is the ACP revision this client negotiates.
const ProtocolVersion = 1

// Capabilities advertises what the client will do on the agent's behalf. The
// zero value advertises nothing, which tells a conforming agent it must run
// its own tools rather than delegate filesystem or terminal work to us.
type Capabilities struct {
	ReadTextFile  bool
	WriteTextFile bool
	Terminal      bool
}

// Update is a normalized session/update event. The typed fields are populated
// per Kind; Raw always carries the untouched update object for callers that
// need fields beyond the common ones.
type Update struct {
	Kind  string          // sessionUpdate discriminator, e.g. "agent_message_chunk"
	Text  string          // flattened text content (message/thought chunks)
	Tool  *ToolCall       // tool_call / tool_call_update
	Plan  []PlanEntry     // plan
	Usage *Usage          // usage_update (and synthetic end-of-turn usage)
	Raw   json.RawMessage // the full update object
}

// ToolCall is a normalized tool_call / tool_call_update. It is keyed by ID so a
// renderer can upsert status transitions (pending -> in_progress -> completed)
// in place rather than printing a new block each time.
type ToolCall struct {
	ID       string
	Title    string
	Kind     string
	Status   string
	Content  []ToolContent
	RawInput json.RawMessage // the tool's input (e.g. the command being run)
}

// ToolContent is one item of a tool call's content: free text, a file diff, or
// a reference to a terminal the agent is driving.
type ToolContent struct {
	Type     string // content | diff | terminal
	Text     string
	Diff     *Diff
	Terminal string
}

// Diff is a proposed or applied file edit.
type Diff struct {
	Path    string
	OldText string
	NewText string
}

// PlanEntry is one step of an agent plan.
type PlanEntry struct {
	Status  string `json:"status"`
	Content string `json:"content"`
}

// Usage is token/cost accounting for the context window.
type Usage struct {
	Used   int
	Window int
	Cost   float64
	In     int
	Out    int
}

// ModelInfo describes a model the agent offers, including its context window.
type ModelInfo struct {
	ID     string
	Name   string
	Window int
}

// RPCError is a JSON-RPC error returned to the agent from a client handler.
type RPCError struct {
	Code    int    `json:"code"`
	Message string `json:"message"`
}

// Handlers are the caller's hooks into a live session.
type Handlers struct {
	// OnUpdate receives every session/update for the active session.
	OnUpdate func(Update)
	// OnRequest answers an agent -> client request (e.g. permission). A nil
	// handler, or one returning a nil result and nil error, replies "method
	// not found" so the agent falls back to its own behavior.
	OnRequest func(method string, params json.RawMessage) (any, *RPCError)
	// OnExit fires once when the agent process ends.
	OnExit func(err error)
}

// Client is a running ACP agent and the wire to it.
type Client struct {
	cmd   *exec.Cmd
	stdin io.WriteCloser
	h     Handlers

	wmu    sync.Mutex // serializes writes to stdin
	pmu    sync.Mutex // guards nextID/pending/ended
	ended  bool
	nextID int
	pend   map[int]chan rpcResp

	model  string      // current model id (from initialize)
	models []ModelInfo // available models + their context windows
}

type rpcResp struct {
	result json.RawMessage
	err    *RPCError
}

type wireMsg struct {
	ID     *json.RawMessage `json:"id,omitempty"`
	Method string           `json:"method,omitempty"`
	Params json.RawMessage  `json:"params,omitempty"`
	Result json.RawMessage  `json:"result,omitempty"`
	Error  *RPCError        `json:"error,omitempty"`
}

// drainTime is how long output may still arrive after the agent has ended. A program it left
// behind can hold the pipe open for ever.
const drainTime = 2 * time.Second

// Spawn starts the agent described by argv in cwd and begins reading its
// output. stderr, if non-nil, receives the agent's diagnostic stream.
func Spawn(argv []string, cwd string, stderr io.Writer, h Handlers) (*Client, error) {
	if len(argv) == 0 {
		return nil, fmt.Errorf("acp: empty argv")
	}
	cmd := exec.Command(argv[0], argv[1:]...)
	cmd.Dir = cwd
	cmd.Stderr = stderr
	stdin, err := cmd.StdinPipe()
	if err != nil {
		return nil, err
	}
	// Our own pipe, because Wait closes one from StdoutPipe before the last answer has been read.
	stdout, output, err := os.Pipe()
	if err != nil {
		stdin.Close()
		return nil, err
	}
	cmd.Stdout = output
	cmd.WaitDelay = drainTime
	err = cmd.Start()
	output.Close()
	if err != nil {
		stdout.Close()
		return nil, fmt.Errorf("acp: spawn %s: %w", argv[0], err)
	}
	c := &Client{cmd: cmd, stdin: stdin, h: h, nextID: 1, pend: map[int]chan rpcResp{}}
	drained := make(chan struct{})
	go func() {
		defer close(drained)
		wait := drainTime // Without its output we can no longer follow it, but it may be about to end by itself.
		if c.read(stdout) != nil {
			wait = 0
		}
		time.AfterFunc(wait, func() { cmd.Process.Kill() })
		c.failPending(&RPCError{Code: -1, Message: "agent closed its output"})
	}()
	go func() {
		werr := cmd.Wait()
		select {
		case <-drained:
		case <-time.After(drainTime):
		}
		stdout.Close()
		c.failPending(&RPCError{Code: -1, Message: "agent exited"})
		if c.h.OnExit != nil {
			c.h.OnExit(werr)
		}
	}()
	return c, nil
}

// read demultiplexes the agent's newline-delimited JSON stream into responses,
// notifications, and agent->client requests.
func (c *Client) read(r io.Reader) error {
	sc := bufio.NewScanner(r)
	sc.Buffer(make([]byte, 1<<16), 1<<24)
	for sc.Scan() {
		line := sc.Bytes()
		if len(line) == 0 {
			continue
		}
		var m wireMsg
		if json.Unmarshal(line, &m) != nil {
			continue // undecodable line: ignore
		}
		switch {
		case m.Method != "" && m.ID != nil:
			c.serve(m) // agent -> client request
		case m.Method != "":
			c.dispatch(m) // notification
		case m.ID != nil:
			c.settle(m) // response to one of our requests
		}
	}
	return sc.Err()
}

// dispatch normalizes a session/update notification. It discriminates on
// sessionUpdate first, then decodes the shape that kind actually carries —
// content is an object for message chunks but an array for tool calls.
func (c *Client) dispatch(m wireMsg) {
	if m.Method != "session/update" || c.h.OnUpdate == nil {
		return
	}
	var p struct {
		Update json.RawMessage `json:"update"`
	}
	if json.Unmarshal(m.Params, &p) != nil || p.Update == nil {
		return
	}
	var disc struct {
		Kind string `json:"sessionUpdate"`
	}
	_ = json.Unmarshal(p.Update, &disc)
	u := Update{Kind: disc.Kind, Raw: p.Update}
	switch disc.Kind {
	case "agent_message_chunk", "agent_thought_chunk", "user_message_chunk":
		var x struct {
			Content struct {
				Text string `json:"text"`
			} `json:"content"`
		}
		_ = json.Unmarshal(p.Update, &x)
		u.Text = x.Content.Text
	case "tool_call", "tool_call_update":
		u.Tool = parseTool(p.Update)
	case "plan":
		var x struct {
			Entries []PlanEntry `json:"entries"`
		}
		_ = json.Unmarshal(p.Update, &x)
		u.Plan = x.Entries
	case "usage_update":
		var x struct {
			Used int     `json:"used"`
			Size int     `json:"size"`
			Cost float64 `json:"cost"`
		}
		_ = json.Unmarshal(p.Update, &x)
		u.Usage = &Usage{Used: x.Used, Window: x.Size, Cost: x.Cost}
	}
	c.h.OnUpdate(u)
}

// parseTool decodes the tool_call content array, discriminating each item by
// its type into text, diff, or terminal — mirroring ACP's ToolCallContent.
func parseTool(raw json.RawMessage) *ToolCall {
	var x struct {
		ID      string `json:"toolCallId"`
		Title   string `json:"title"`
		Kind    string `json:"kind"`
		Status  string `json:"status"`
		Content []struct {
			Type    string `json:"type"`
			Text    string `json:"text"`
			Content struct {
				Text string `json:"text"`
			} `json:"content"`
			Path       string `json:"path"`
			OldText    string `json:"oldText"`
			NewText    string `json:"newText"`
			TerminalID string `json:"terminalId"`
		} `json:"content"`
		RawInput json.RawMessage `json:"rawInput"`
	}
	_ = json.Unmarshal(raw, &x)
	t := &ToolCall{ID: x.ID, Title: x.Title, Kind: x.Kind, Status: x.Status, RawInput: x.RawInput}
	for _, it := range x.Content {
		tc := ToolContent{Type: it.Type}
		switch it.Type {
		case "diff":
			tc.Diff = &Diff{Path: it.Path, OldText: it.OldText, NewText: it.NewText}
		case "terminal":
			tc.Terminal = it.TerminalID
		default:
			tc.Text = it.Text
			if tc.Text == "" {
				tc.Text = it.Content.Text
			}
		}
		t.Content = append(t.Content, tc)
	}
	return t
}

func (c *Client) serve(m wireMsg) {
	var result any
	var rerr *RPCError
	if c.h.OnRequest != nil {
		result, rerr = c.h.OnRequest(m.Method, m.Params)
	}
	if result == nil && rerr == nil {
		rerr = &RPCError{Code: -32601, Message: "method not found"}
	}
	if rerr != nil {
		c.write(map[string]any{"jsonrpc": "2.0", "id": m.ID, "error": rerr})
		return
	}
	c.write(map[string]any{"jsonrpc": "2.0", "id": m.ID, "result": result})
}

func (c *Client) settle(m wireMsg) {
	var id int
	if json.Unmarshal(*m.ID, &id) != nil {
		return // non-integer id (vendor self-messages): not ours
	}
	c.pmu.Lock()
	ch := c.pend[id]
	delete(c.pend, id)
	c.pmu.Unlock()
	if ch != nil {
		ch <- rpcResp{result: m.Result, err: m.Error}
	}
}

// failPending answers every open request with e, and later ones fail at once.
func (c *Client) failPending(e *RPCError) {
	c.pmu.Lock()
	c.ended = true
	for id, ch := range c.pend {
		delete(c.pend, id)
		ch <- rpcResp{err: e}
	}
	c.pmu.Unlock()
}

func (c *Client) write(v any) error {
	b, err := json.Marshal(v)
	if err != nil {
		return err
	}
	c.wmu.Lock()
	defer c.wmu.Unlock()
	_, err = c.stdin.Write(append(b, '\n'))
	return err
}

// call sends a request and blocks until its response arrives or the agent dies.
func (c *Client) call(method string, params any) (json.RawMessage, error) {
	c.pmu.Lock()
	if c.ended {
		c.pmu.Unlock()
		return nil, fmt.Errorf("acp: %s: agent exited", method)
	}
	id := c.nextID
	c.nextID++
	ch := make(chan rpcResp, 1)
	c.pend[id] = ch
	c.pmu.Unlock()

	if err := c.write(map[string]any{"jsonrpc": "2.0", "id": id, "method": method, "params": params}); err != nil {
		c.pmu.Lock()
		delete(c.pend, id)
		c.pmu.Unlock()
		return nil, fmt.Errorf("acp: %s: %w", method, err)
	}
	resp := <-ch
	if resp.err != nil {
		return nil, fmt.Errorf("acp: %s: %s (%d)", method, resp.err.Message, resp.err.Code)
	}
	return resp.result, nil
}

func (c *Client) notify(method string, params any) {
	c.write(map[string]any{"jsonrpc": "2.0", "method": method, "params": params})
}

// Initialize performs the ACP handshake, advertising the given capabilities,
// and records the agent's current model and the context window of each model.
func (c *Client) Initialize(name string, caps Capabilities) error {
	res, err := c.call("initialize", map[string]any{
		"protocolVersion": ProtocolVersion,
		"clientCapabilities": map[string]any{
			"fs":       map[string]any{"readTextFile": caps.ReadTextFile, "writeTextFile": caps.WriteTextFile},
			"terminal": caps.Terminal,
		},
		"clientInfo": map[string]any{"name": name, "title": name, "version": "1"},
	})
	if err != nil {
		return err
	}
	var r struct {
		Meta struct {
			ModelState struct {
				CurrentModelID  string `json:"currentModelId"`
				AvailableModels []struct {
					ModelID string `json:"modelId"`
					Name    string `json:"name"`
					Meta    struct {
						TotalContextTokens int `json:"totalContextTokens"`
					} `json:"_meta"`
				} `json:"availableModels"`
			} `json:"modelState"`
		} `json:"_meta"`
	}
	_ = json.Unmarshal(res, &r)
	c.model = r.Meta.ModelState.CurrentModelID
	for _, m := range r.Meta.ModelState.AvailableModels {
		c.models = append(c.models, ModelInfo{ID: m.ModelID, Name: m.Name, Window: m.Meta.TotalContextTokens})
	}
	return nil
}

// CurrentModel returns the active model id.
func (c *Client) CurrentModel() string { return c.model }

// Window returns the context window (tokens) of the current model, 0 if unknown.
func (c *Client) Window() int { return c.windowFor(c.model) }

func (c *Client) windowFor(id string) int {
	for _, m := range c.models {
		if m.ID == id {
			return m.Window
		}
	}
	if len(c.models) > 0 {
		return c.models[0].Window
	}
	return 0
}

// NewSession opens a fresh conversation rooted at cwd and returns its id.
func (c *Client) NewSession(cwd string) (string, error) {
	res, err := c.call("session/new", map[string]any{"cwd": cwd, "mcpServers": []any{}})
	if err != nil {
		return "", err
	}
	var r struct {
		SessionID string `json:"sessionId"`
		ID        string `json:"id"`
	}
	_ = json.Unmarshal(res, &r)
	if r.SessionID != "" {
		return r.SessionID, nil
	}
	return r.ID, nil
}

// Prompt sends a user message and blocks for the whole turn, returning the
// agent's stop reason. Streaming output arrives through Handlers.OnUpdate while
// this call is in flight; an end-of-turn usage Update is emitted from the
// response accounting so callers see a final token tally.
func (c *Client) Prompt(sessionID, text string) (string, error) {
	res, err := c.call("session/prompt", map[string]any{
		"sessionId": sessionID,
		"prompt":    []any{map[string]any{"type": "text", "text": text}},
	})
	if err != nil {
		return "", err
	}
	var r struct {
		StopReason string `json:"stopReason"`
		Meta       struct {
			InputTokens  int    `json:"inputTokens"`
			OutputTokens int    `json:"outputTokens"`
			TotalTokens  int    `json:"totalTokens"`
			ModelID      string `json:"modelId"`
		} `json:"_meta"`
	}
	_ = json.Unmarshal(res, &r)
	if c.h.OnUpdate != nil && r.Meta.TotalTokens > 0 {
		win := c.windowFor(r.Meta.ModelID)
		if win == 0 {
			win = c.Window()
		}
		c.h.OnUpdate(Update{Kind: "usage_update", Usage: &Usage{
			Used: r.Meta.TotalTokens, In: r.Meta.InputTokens, Out: r.Meta.OutputTokens, Window: win,
		}})
	}
	return r.StopReason, nil
}

// Cancel asks the agent to abort the active turn for a session.
func (c *Client) Cancel(sessionID string) {
	c.notify("session/cancel", map[string]any{"sessionId": sessionID})
}

// Close terminates the agent process.
func (c *Client) Close() {
	c.stdin.Close()
	if c.cmd.Process != nil {
		c.cmd.Process.Kill()
	}
}
