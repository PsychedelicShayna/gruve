package acp

import (
	"strings"
	"testing"
	"time"
)

func spawn(t *testing.T, script string) (*Client, chan error) {
	ended := make(chan error, 1)
	c, err := Spawn([]string{"sh", "-c", script}, t.TempDir(), nil, Handlers{OnExit: func(err error) { ended <- err }})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(c.Close)
	return c, ended
}

func within[T any](t *testing.T, limit time.Duration, what string, get func() T) T {
	t.Helper()
	got := make(chan T, 1)
	go func() { got <- get() }()
	select {
	case value := <-got:
		return value
	case <-time.After(limit):
		t.Fatalf("%s took longer than %v", what, limit)
		panic("unreachable")
	}
}

// The answer is far longer than a pipe holds at once, so much of it is unread when the agent ends.
func TestKeepsTheAnswerOfAnAgentThatEndsAtOnce(t *testing.T) {
	for range 20 {
		c, _ := spawn(t, `read request; awk 'BEGIN {for (i = 0; i < 500; i++) print "{\"method\":\"other\",\"params\":\"padding padding padding\"}"}'; echo '{"id":1,"result":{"sessionId":"one"}}'`)
		id := within(t, 10*time.Second, "the answer", func() string {
			id, err := c.NewSession("/")
			if err != nil {
				t.Error(err)
			}
			return id
		})
		if id != "one" {
			t.Fatalf("session %q", id)
		}
	}
}

func TestCallsFailOnceTheAgentHasEnded(t *testing.T) {
	c, ended := spawn(t, "read request")
	call := func() error { _, err := c.NewSession("/"); return err }
	if within(t, 10*time.Second, "an open call", call) == nil {
		t.Error("an open call succeeded without an answer")
	}
	within(t, 10*time.Second, "noticing the end", func() error { return <-ended })
	if within(t, time.Second, "a later call", call) == nil {
		t.Error("a later call succeeded")
	}
}

func TestACallFailsWhenTheAgentDoesNotReadIt(t *testing.T) {
	c, _ := spawn(t, "exec 0<&-; echo '{}'; sleep 20")
	err := within(t, 10*time.Second, "the calls", func() error {
		for {
			// The first may still fit in the pipe, before the agent has closed its end.
			time.Sleep(50 * time.Millisecond)
			if err := c.write(map[string]string{}); err != nil {
				_, err := c.NewSession("/")
				return err
			}
		}
	})
	if err == nil || !strings.Contains(err.Error(), "session/new") {
		t.Errorf("the failure was %v", err)
	}
}

func TestAProgramTheAgentLeftBehindDoesNotHoldItsEnd(t *testing.T) {
	_, ended := spawn(t, "sleep 20 & exit 3")
	if err := within(t, 10*time.Second, "noticing the end", func() error { return <-ended }); err == nil {
		t.Error("the exit status was lost")
	}
}

func TestAnAgentThatClosesItsOutputIsEnded(t *testing.T) {
	_, ended := spawn(t, "exec 1>&-; exec sleep 20")
	within(t, 10*time.Second, "ending it", func() error { return <-ended })
}
