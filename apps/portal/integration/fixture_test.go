//go:build linux

// Package integration runs a real receiver binary with disposable loopback
// endpoints and fake desktop tools. It never needs a display or a sound server.
package integration

import (
	"bufio"
	"bytes"
	"context"
	"crypto/sha256"
	"crypto/tls"
	"crypto/x509"
	"encoding/binary"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

// The child has no inherited PATH, desktop session or credentials. It sees
// only our own test binary under the names the receiver expects.
func TestMain(m *testing.M) {
	switch filepath.Base(os.Args[0]) {
	case "pactl":
		if len(os.Args) > 1 && os.Args[1] == "load-module" {
			if err := os.WriteFile("audio", nil, 0600); err != nil {
				os.Exit(1)
			}
			fmt.Println(1)
		}
	case "pw-dump":
		fmt.Println(`[{"id":1,"type":"PipeWire:Interface:Node","info":{"state":"idle","props":{"node.name":"test-source","media.class":"Audio/Source"}}}]`)
		// Also exit if a crashing receiver leaves this test double behind.
		parent := os.Getppid()
		for parent != 1 && os.Getppid() == parent {
			time.Sleep(100 * time.Millisecond)
		}
	case "xmodmap":
		fmt.Print("keycode 37 = Control_L\nkeycode 50 = Shift_L\nkeycode 64 = Alt_L\nkeycode 133 = Super_L\n")
	case "xdotool":
		f, err := os.OpenFile("input", os.O_CREATE|os.O_APPEND|os.O_WRONLY, 0600)
		if err != nil {
			os.Exit(1)
		}
		defer f.Close()
		if len(os.Args) > 1 && os.Args[1] != "-" {
			fmt.Fprintln(f, strings.Join(os.Args[1:], " "))
			return
		}
		lines := bufio.NewScanner(os.Stdin)
		for lines.Scan() {
			fmt.Fprintln(f, lines.Text())
			if strings.Contains(lines.Text(), "getmouselocation --shell") {
				fmt.Print("X=0\nY=0\nSCREEN=0\nWINDOW=0\n")
			}
		}
	default:
		os.Exit(m.Run())
	}
}

func must(t *testing.T, err error) {
	t.Helper()
	if err != nil {
		t.Fatal(err)
	}
}

type fixture struct {
	*testing.T
	bin, dir, config, input, pin string
	tls                          *tls.Config
}

func (f *fixture) command(args ...string) *exec.Cmd {
	cmd := exec.CommandContext(f.Context(), f.bin, args...)
	cmd.Dir = f.dir
	cmd.Env = []string{"PATH=" + f.dir, "HOME=" + f.dir, "TMPDIR=" + f.dir, "XDG_RUNTIME_DIR=" + f.dir, "XDG_SESSION_TYPE=x11", "DISPLAY=fixture.invalid:9999", "GORACE=atexit_sleep_ms=0"}
	cmd.WaitDelay = time.Second
	return cmd
}

func (f *fixture) cli(args ...string) []byte {
	f.Helper()
	b, err := f.command(append([]string{"-config", f.config}, args...)...).Output()
	if err != nil {
		f.Fatalf("%s failed: %v", args[0], err)
	}
	return b
}

func newFixture(t *testing.T) *fixture {
	bin := os.Getenv("PORTAL_TEST_BINARY")
	if bin == "" {
		t.Skip("set PORTAL_TEST_BINARY to the absolute path of a test voiceportald build")
	}
	if !filepath.IsAbs(bin) {
		t.Fatal("test binary path must be absolute")
	}
	f := &fixture{T: t, bin: bin, dir: t.TempDir()}
	exe, err := os.Executable()
	must(t, err)
	for _, name := range []string{"pactl", "pw-dump", "xmodmap", "xdotool"} {
		must(t, os.Symlink(exe, filepath.Join(f.dir, name)))
	}
	tlsDir := filepath.Join(f.dir, "tls")
	must(t, f.command("-init-tls", tlsDir).Run())
	identity, err := tls.LoadX509KeyPair(filepath.Join(tlsDir, "server-cert.pem"), filepath.Join(tlsDir, "server-key.pem"))
	must(t, err)
	leaf, err := x509.ParseCertificate(identity.Certificate[0])
	must(t, err)
	f.pin = fmt.Sprintf("%x", sha256.Sum256(leaf.RawSubjectPublicKeyInfo))
	f.tls = &tls.Config{MinVersion: tls.VersionTLS12, InsecureSkipVerify: true, // Match the exact freshly provisioned leaf.
		VerifyConnection: func(cs tls.ConnectionState) error {
			if len(cs.PeerCertificates) == 0 || !bytes.Equal(cs.PeerCertificates[0].Raw, identity.Certificate[0]) {
				return errors.New("unexpected test certificate")
			}
			return nil
		}}
	must(t, f.command("-init-phones", filepath.Join(f.dir, "phones.json")).Run())
	return f
}

func freeEndpoint(t *testing.T) string {
	t.Helper()
	ln, err := net.Listen("tcp4", "127.0.0.1:0")
	must(t, err)
	defer ln.Close()
	udp, err := net.ListenPacket("udp4", ln.Addr().String())
	must(t, err)
	defer udp.Close()
	return ln.Addr().String()
}

func (f *fixture) start(input bool) string {
	f.Helper()
	work := f.TempDir()
	addr := freeEndpoint(f.T)
	config := filepath.Join(work, "config")
	settings := fmt.Sprintf("listen=%s\nsource_name=test-source\nfifo=%s/audio\nclipboard=off\ntoken=shared-fixture\ntls_cert=%s/tls/server-cert.pem\ntls_key=%s/tls/server-key.pem\nphones_file=%s/phones.json\n", addr, work, f.dir, f.dir, f.dir)
	if input {
		f.config = config
		for f.input == "" || f.input == addr {
			f.input = freeEndpoint(f.T)
		}
		settings += fmt.Sprintf("input=on\ninput_allow=127.0.0.1\ninput_listen=%s\ninput_token=%s\n", f.input, sharedInput)
	}
	must(f.T, os.WriteFile(config, []byte(settings), 0600))
	cmd := f.command("-config", config)
	cmd.Dir = work
	// The test context is cancelled just before Cleanup callbacks. Allow the
	// receiver to shut down and reap its fake backend before checking its exit.
	cmd.Cancel = func() error { return cmd.Process.Signal(os.Interrupt) }
	must(f.T, cmd.Start())
	f.Cleanup(func() {
		if err := cmd.Wait(); err != nil && !errors.Is(err, context.Canceled) {
			f.Errorf("receiver shutdown: %v", err)
		}
	})
	for end := time.Now().Add(5 * time.Second); time.Now().Before(end); time.Sleep(20 * time.Millisecond) {
		conn, err := tls.DialWithDialer(&net.Dialer{Timeout: time.Second}, "tcp", addr, f.tls)
		if err != nil {
			continue
		}
		_, b := f.request(conn, 1, "shared-fixture", make([]byte, 8))
		conn.Close()
		if bytes.Contains(b, []byte(`"udp":"listening"`)) {
			return addr
		}
	}
	f.Fatal("test receiver did not start")
	return ""
}

func (f *fixture) connect(addr string) *tls.Conn {
	f.Helper()
	c, err := tls.DialWithDialer(&net.Dialer{Timeout: 2 * time.Second}, "tcp", addr, f.tls)
	must(f.T, err)
	f.Cleanup(func() { c.Close() })
	return c
}

func (f *fixture) read(c net.Conn, n int) []byte {
	if n < 0 || n > 16384 {
		f.Fatal("unexpected reply length")
	}
	b := make([]byte, n)
	_, err := io.ReadFull(c, b)
	must(f.T, err)
	return b
}

type phone struct {
	Token  string
	Input  string `json:"input_token"`
	Status string
}

func (f *fixture) pair(name string) phone {
	f.Helper()
	cmd := f.command("-config", f.config, "-pair", "-pair-name", name, "-pair-host", "127.0.0.1")
	output, err := cmd.StdoutPipe()
	must(f.T, err)
	must(f.T, cmd.Start())
	defer func() {
		if cmd.ProcessState == nil {
			_ = cmd.Process.Kill()
			_ = cmd.Wait()
		}
	}()
	lines := bufio.NewScanner(output)
	var png string
	for lines.Scan() {
		if path, ok := strings.CutPrefix(lines.Text(), "Temporary PNG: "); ok {
			png = path
			break
		}
	}
	if filepath.Dir(png) != f.dir {
		f.Fatal("missing private pairing PNG")
	}
	ctx, cancel := context.WithTimeout(f.Context(), 5*time.Second)
	defer cancel()
	decoder := exec.CommandContext(ctx, "zbarimg", "--nodbus", "--quiet", "--raw", png)
	decoder.Dir = f.dir
	decoder.Env = []string{"HOME=" + f.dir, "TMPDIR=" + f.dir}
	raw, err := decoder.Output()
	must(f.T, err)
	var offer struct {
		Pin, Code string
		Port      int
	}
	if !bytes.HasPrefix(raw, []byte("VP1:")) || json.Unmarshal(raw[4:], &offer) != nil || offer.Pin != f.pin || len(offer.Code) != 64 {
		f.Fatal("invalid invitation")
	}
	c := f.connect(fmt.Sprintf("127.0.0.1:%d", offer.Port))
	defer c.Close()
	must(f.T, c.SetDeadline(time.Now().Add(3*time.Second)))
	_, err = io.WriteString(c, "VPP1"+offer.Code)
	must(f.T, err)
	header := f.read(c, 8)
	if string(header[:4]) != "VPR1" {
		f.Fatal("invalid pairing reply")
	}
	var p phone
	must(f.T, json.Unmarshal(f.read(c, int(binary.BigEndian.Uint32(header[4:]))), &p))
	if p.Status != "ok" || len(p.Input) != 32 || len(p.Token) != 32 || !strings.HasPrefix(p.Token, "vp1_") {
		f.Fatal("missing individual credentials")
	}
	_, err = io.WriteString(c, "VPA1")
	must(f.T, err)
	for lines.Scan() {
	}
	must(f.T, cmd.Wait())
	return p
}
