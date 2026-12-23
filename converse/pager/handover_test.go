package main

import (
	"bufio"
	"fmt"
	"net"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

// slowRoute handles one connection after another, like every route that stays, and takes a while
// for each phrase, like pasting does.
func slowRoute(t *testing.T, path string, handled chan<- string) {
	listener, err := net.Listen("unix", path)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { listener.Close() })
	go func() {
		for {
			conn, err := listener.Accept()
			if err != nil {
				return
			}
			for lines := bufio.NewScanner(conn); lines.Scan(); {
				time.Sleep(20 * time.Millisecond)
				text, _ := parseSegment(lines.Text())
				handled <- text
			}
			conn.Close()
		}
	}()
}

// `gruve listen` stops the pager once an empty connection, made after the listener has ended, is
// closed. By then the other route must have handled every phrase, in order.
func TestStopsOnlyAfterTheOtherRouteHasHandledEverything(t *testing.T) {
	folder := t.TempDir()
	handled := make(chan string, 100)
	slowRoute(t, filepath.Join(folder, "fallback.sock"), handled)
	s := &Server{fallbackPath: filepath.Join(folder, "fallback.sock"), subs: map[int]chan Snapshot{}}
	input, err := net.Listen("unix", filepath.Join(folder, "input.sock"))
	if err != nil {
		t.Fatal(err)
	}
	defer input.Close()
	go s.serveInput(input)

	dial := func() net.Conn {
		conn, err := net.Dial("unix", input.Addr().String())
		if err != nil {
			t.Fatal(err)
		}
		return conn
	}
	for session := range 2 {
		var said []string
		listener := dial()
		for i := range 20 {
			said = append(said, fmt.Sprintf("phrase %d of %d", i, session))
			fmt.Fprintf(listener, `{"label":"speech","text":"%s"}`+"\n", said[i])
		}
		listener.Close()
		last := dial()
		last.(*net.UnixConn).CloseWrite()
		last.SetReadDeadline(time.Now().Add(10 * time.Second))
		if _, err := last.Read(make([]byte, 1)); err == nil || strings.Contains(err.Error(), "timeout") {
			t.Fatalf("the connection was not closed: %v", err)
		}
		last.Close()
		for i, want := range said {
			select {
			case got := <-handled:
				if got != want {
					t.Fatalf("phrase %d was %q", i, got)
				}
			default:
				t.Fatalf("only %d of %d phrases were handled", i, len(said))
			}
		}
	}
}
