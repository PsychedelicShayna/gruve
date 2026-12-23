// socket.go — Unix socket client utilities. sendToSocket handles
// the half-close protocol for talking to the daemon, and
// resolveInputText determines what text to speak from CLI flags,
// positional args, or piped stdin.

package main

import (
	"fmt"
	"io"
	"net"
	"os"
	"strings"
	"time"

	"github.com/PsychedelicShayna/gruve/deliver/clipboard"
)

// sendToSocket connects to a Unix domain socket, sends the
// payload, performs a half-close (so the server sees EOF on its
// read side), then reads back the full reply.
func sendToSocket(path string, payload string) (string, error) {
	conn, err := net.DialTimeout("unix", path, 2*time.Second)
	if err != nil {
		return "", err
	}
	defer conn.Close()

	if _, err := io.WriteString(conn, payload); err != nil {
		return "", err
	}

	// Half-close: signal we're done writing so the server
	// can detect EOF.
	if unix, ok := conn.(*net.UnixConn); ok {
		_ = unix.CloseWrite()
	}

	reply, _ := io.ReadAll(conn)
	return string(reply), nil
}

// resolveInputText resolves the text to speak from (in priority
// order): the --primary or --clipboard flag, positional args, or
// piped stdin.
func resolveInputText(
	args []string,
	primary, copied bool,
) (string, error) {
	if primary {
		return clipboard.Read("primary")
	}

	if copied {
		return clipboard.Read("clipboard")
	}

	if len(args) > 0 {
		return strings.Join(args, " "), nil
	}

	stat, err := os.Stdin.Stat()
	if err == nil && stat.Mode()&os.ModeCharDevice == 0 {
		data, err := io.ReadAll(os.Stdin)
		return string(data), err
	}

	return "", fmt.Errorf("no text given")
}
