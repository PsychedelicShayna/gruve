// server.go — Unix socket server for the speech daemon. Owns the control
// socket; the daemon creates only its resident voice's speech socket.

package main

import (
	"bufio"
	"context"
	"errors"
	"fmt"
	"io"
	"log"
	"net"
	"os"
	"path/filepath"
	"strings"
)

// openUnixSocket creates a Unix domain socket at path, removing any stale
// socket file first. The socket is chmod'd to 0600.
func openUnixSocket(path string) (net.Listener, error) {
	if err := os.MkdirAll(filepath.Dir(path), 0700); err != nil {
		return nil, err
	}

	_ = os.Remove(path)

	ln, err := net.Listen("unix", path)
	if err != nil {
		return nil, err
	}

	if err := os.Chmod(path, 0600); err != nil {
		_ = ln.Close()
		return nil, err
	}

	return ln, nil
}

func runAcceptLoop(
	ctx context.Context,
	ln net.Listener,
	handler func(net.Conn),
) {
	for {
		conn, err := ln.Accept()
		if err != nil {
			if ctx.Err() != nil || errors.Is(err, net.ErrClosed) {
				return
			}
			log.Printf("accept failed on %s: %v", ln.Addr(), err)
			continue
		}
		go handler(conn)
	}
}

func dispatchCommand(conn net.Conn, daemon *Daemon, command string) {
	if name, found := strings.CutPrefix(command, "/voice "); found {
		fields := strings.Fields(name)
		if len(fields) == 0 {
			fmt.Fprintln(conn, "ERR voice name is required")
			return
		}
		canonical, err := resolveVoice(daemon.cfg, fields[0])
		if err == nil {
			err = daemon.UseVoice(canonical, fields[1:]...)
		}
		if err != nil {
			fmt.Fprintf(conn, "ERR %v\n", err)
		} else {
			fmt.Fprintf(conn, "OK voice=%s\n", canonical)
		}
		return
	}
	switch command {
	case "/stop", "stop":
		daemon.Stop(false)
		fmt.Fprintln(conn, "OK stopped")

	case "/clear", "clear":
		daemon.Stop(true)
		fmt.Fprintln(conn, "OK cleared")

	case "/status", "status":
		fmt.Fprint(conn, daemon.Status())

	default:
		fmt.Fprintf(conn, "ERR unknown command %q\n", command)
	}
}

// handleControlConn reads a single line from the control socket and dispatches
// it as a command.
func handleControlConn(conn net.Conn, daemon *Daemon) {
	defer conn.Close()

	scanner := bufio.NewScanner(conn)
	if !scanner.Scan() {
		fmt.Fprintln(conn, "ERR empty command")
		return
	}

	dispatchCommand(conn, daemon, strings.TrimSpace(scanner.Text()))
}

// handleVoiceConn reads the full payload from a voice socket connection. Plain
// text is enqueued for synthesis; lines starting with "/" are dispatched as
// control commands.
func handleVoiceConn(conn net.Conn, daemon *Daemon, voiceName string) {
	defer conn.Close()

	data, err := io.ReadAll(conn)
	if err != nil {
		fmt.Fprintf(conn, "ERR read: %v\n", err)
		return
	}

	text := strings.TrimSpace(string(data))

	if text == "" {
		fmt.Fprintln(conn, "ERR empty request")
		return
	}

	if strings.HasPrefix(text, "/") {
		dispatchCommand(conn, daemon, text)
		return
	}

	req, err := daemon.Enqueue(voiceName, text)
	if err != nil {
		fmt.Fprintf(conn, "ERR %v\n", err)
		return
	}
	fmt.Fprintf(conn, "OK queued id=%d voice=%s\n", req.ID, voiceName)
}

// runDaemon starts the default resident voice and the control listener, then
// blocks until ctx is cancelled.
func runDaemon(ctx context.Context, cfg Config) error {
	if err := os.MkdirAll(cfg.Daemon.SocketDir, 0700); err != nil {
		return err
	}

	daemon, err := NewDaemon(ctx, cfg)
	if err != nil {
		return err
	}
	defer daemon.Close()

	name, err := resolveVoice(cfg, "")
	if err != nil {
		return err
	}
	if err := daemon.UseVoice(name); err != nil {
		return err
	}
	go daemon.RunDispatcher()

	control, err := openUnixSocket(controlSocketPath(cfg))
	if err != nil {
		return err
	}
	defer control.Close()
	go runAcceptLoop(ctx, control, func(conn net.Conn) {
		handleControlConn(conn, daemon)
	})

	log.Printf("control listening on %s", controlSocketPath(cfg))

	<-ctx.Done()

	return nil
}
