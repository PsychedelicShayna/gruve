package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"strings"
	"testing"
	"testing/iotest"
)

// These helpers drive the production JSON update path. They never launch
// PipeWire, create consumers, or substitute a production demand setter.
func newTestSourceDemand(t *testing.T, running bool) *sourceDemand {
	t.Helper()
	d := newSourceDemand("test-voiceportal")
	state := "idle"
	if running {
		state = "running"
	}
	data := fmt.Sprintf(`[{"id":73,"type":"PipeWire:Interface:Node","info":{"state":%q,"props":{"node.name":"test-voiceportal","media.class":"Audio/Source"}}}]`, state)
	if err := d.readUpdate(json.NewDecoder(strings.NewReader(data))); err != nil {
		t.Fatal(err)
	}
	assertSourceDemand(t, d, running, "")
	return d
}

func setTestSourceDemandRunning(t *testing.T, d *sourceDemand, running bool) {
	t.Helper()
	state := "idle"
	if running {
		state = "running"
	}
	data := fmt.Sprintf(`[{"id":73,"info":{"state":%q}}]`, state)
	if err := d.readUpdate(json.NewDecoder(strings.NewReader(data))); err != nil {
		t.Fatal(err)
	}
	assertSourceDemand(t, d, running, "")
}

func assertSourceDemand(t *testing.T, d *sourceDemand, want bool, wantErr string) {
	t.Helper()
	got, err := d.hasDemand()
	if wantErr != "" {
		if err == nil || !strings.Contains(err.Error(), wantErr) {
			t.Fatalf("hasDemand = %v, %v; want error containing %q", got, err, wantErr)
		}
		if got {
			t.Fatal("unknown demand was reported as demanded")
		}
		return
	}
	if err != nil || got != want {
		t.Fatalf("hasDemand = %v, %v; want %v, nil", got, err, want)
	}
}

func TestSourceDemandStreamingTransitions(t *testing.T) {
	d := newSourceDemand("voiceportal")
	steps := []struct {
		name string
		data string
		want bool
		err  string
	}{
		{
			name: "unrelated native node is not the source",
			data: `[{"id":4,"type":"PipeWire:Interface:Node","info":{"state":"running","props":{"node.name":"native-recorder","media.class":"Stream/Input/Audio","target.object":"voiceportal","node.description":"voiceportal"}}}]`,
			err:  "is missing",
		},
		{
			name: "match exact node name in initial snapshot",
			data: `[{"id":7,"type":"PipeWire:Interface:Node","info":{"state":"suspended","props":{"node.name":"voiceportal","media.class":"Audio/Source","client.id":10}}}]`,
		},
		{
			name: "native consumer runs source without PulseAudio properties",
			data: `[{"id":7,"type":"PipeWire:Interface:Node","info":{"state":"running"}},{"id":20,"type":"PipeWire:Interface:Link","info":{"state":"active","output-node-id":7,"input-node-id":4}}]`,
			want: true,
		},
		{
			name: "partial properties retain identity and running state",
			data: `[{"id":7,"info":{"props":{"node.description":"Renamed microphone","client.id":11},"params":{"Props":[{"mute":true}]}}}]`,
			want: true,
		},
		{
			name: "same name properties do not clear state",
			data: `[{"id":7,"type":"PipeWire:Interface:Node","info":{"props":{"node.name":"voiceportal"}}}]`,
			want: true,
		},
		{
			name: "state-only idle delta is no demand",
			data: `[{"id":7,"info":{"state":"idle"}}]`,
		},
		{
			name: "suspended is no demand",
			data: `[{"id":7,"info":{"state":"suspended"}}]`,
		},
		{
			name: "properties-only delta preserves suspended",
			data: `[{"id":7,"info":{"props":{"node.driver-id":29}}}]`,
		},
		{
			name: "native consumer resumes",
			data: `[{"id":7,"info":{"state":"running"}}]`,
			want: true,
		},
	}
	var stream strings.Builder
	for _, step := range steps {
		stream.WriteString(step.data)
		stream.WriteByte('\n')
	}
	// A streaming decoder must tolerate JSON tokens split across reads and
	// successive arrays, including arrays containing multiple node events.
	decoder := json.NewDecoder(iotest.OneByteReader(strings.NewReader(stream.String())))
	for _, step := range steps {
		t.Run(step.name, func(t *testing.T) {
			if err := d.readUpdate(decoder); err != nil {
				t.Fatal(err)
			}
			assertSourceDemand(t, d, step.want, step.err)
		})
	}
	if err := d.readUpdate(decoder); !errors.Is(err, io.EOF) {
		t.Fatalf("end of stream = %v; want EOF", err)
	}
}

func TestSourceDemandRemovalAndRecreation(t *testing.T) {
	d := newSourceDemand("voiceportal")
	steps := []struct {
		name string
		data string
		want bool
		err  string
	}{
		{"initial running node", `[{"id":7,"type":"PipeWire:Interface:Node","info":{"state":"running","props":{"node.name":"voiceportal"}}}]`, true, ""},
		{"native removal format", `[{"id":7,"info":null}]`, false, "is missing"},
		{"stale state cannot resurrect removed ID", `[{"id":7,"info":{"state":"running"}}]`, false, "is missing"},
		{"reused ID with different name", `[{"id":7,"type":"PipeWire:Interface:Node","info":{"state":"running","props":{"node.name":"other-source"}}}]`, false, "is missing"},
		{"recreated named node with new ID", `[{"id":9,"type":"PipeWire:Interface:Node","info":{"state":"idle","props":{"node.name":"voiceportal"}}}]`, false, ""},
		{"old ID removal cannot remove new node", `[{"id":7,"info":null}]`, false, ""},
		{"new ID state-only transition", `[{"id":9,"info":{"state":"running"}}]`, true, ""},
		{"renamed away is missing", `[{"id":9,"info":{"props":{"node.name":"not-voiceportal"}}}]`, false, "is missing"},
		{"recreation cannot inherit old running state", `[{"id":9,"type":"PipeWire:Interface:Node","info":{"props":{"node.name":"voiceportal"}}}]`, false, "no known node state"},
		{"state arrives for recreated ID", `[{"id":9,"info":{"state":"suspended"}}]`, false, ""},
		{"non-node ID reuse is not a source", `[{"id":9,"type":"PipeWire:Interface:Client","info":{"props":{"node.name":"voiceportal"}}}]`, false, "is missing"},
	}
	for _, step := range steps {
		t.Run(step.name, func(t *testing.T) {
			if err := d.readUpdate(json.NewDecoder(strings.NewReader(step.data))); err != nil {
				t.Fatal(err)
			}
			assertSourceDemand(t, d, step.want, step.err)
		})
	}
}

func TestSourceDemandUnknownAndErrorStates(t *testing.T) {
	d := newTestSourceDemand(t, true)
	for _, step := range []struct {
		data string
		err  string
	}{
		{`[{"id":73,"info":{"state":"creating"}}]`, `state "creating"`},
		{`[{"id":73,"info":{"state":"error","error":"native node failed"}}]`, "native node failed"},
		{`[{"id":73,"info":{"props":{"node.description":"Still failed"}}}]`, "native node failed"},
		{`[{"id":73,"info":{"state":null}}]`, `state ""`},
	} {
		if err := d.readUpdate(json.NewDecoder(strings.NewReader(step.data))); err != nil {
			t.Fatal(err)
		}
		assertSourceDemand(t, d, false, step.err)
	}
	setTestSourceDemandRunning(t, d, true)
}

func TestSourceDemandStreamFailureIsNotNoConsumer(t *testing.T) {
	for _, tc := range []struct {
		name string
		data string
		err  string
	}{
		{"monitor EOF", `[]`, "EOF"},
		{"truncated batch", `[{"id":73,"info":`, "unexpected EOF"},
		{"invalid JSON", `not JSON`, "invalid character"},
		{"invalid batch shape", `null`, "not an array"},
		{"invalid node state type", `[{"id":73,"info":{"state":23}}]`, "decode PipeWire node 73 state"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			d := newTestSourceDemand(t, true)
			d.readUpdates(strings.NewReader(tc.data))
			assertSourceDemand(t, d, false, tc.err)
			// Even another valid update cannot revive a failed monitor.
			if err := d.readUpdate(json.NewDecoder(strings.NewReader(`[{"id":73,"info":{"state":"idle"}}]`))); err != nil {
				t.Fatal(err)
			}
			assertSourceDemand(t, d, false, tc.err)
		})
	}
}

func TestPipeSourceDemandRequiresLiveMonitor(t *testing.T) {
	live := &pipeSource{module: "test-module", fd: -1}
	if got, err := live.hasDemand(); got || !errors.Is(err, errSourceDemandUninitialized) {
		t.Fatalf("unmonitored live demand = %v, %v", got, err)
	}
}
