package main

import (
	"context"
	"encoding/json"
	"errors"
	"image/png"
	"net/netip"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"rsc.io/qr"
)

func TestPairInvitationAndPrivateImage(t *testing.T) {
	dir := t.TempDir()
	t.Setenv("TMPDIR", dir)
	pin, err := provisionIdentity(dir)
	if err != nil {
		t.Fatal(err)
	}
	cfg := defaultConfig()
	cfg.Listen = ":18080"
	cfg.TLSCert = filepath.Join(dir, "server-cert.pem")
	cfg.TLSKey = filepath.Join(dir, "server-key.pem")
	o := testPairOffer(t, cfg)
	server, err := serverTLS(o.cfg)
	if err != nil {
		t.Fatal(err)
	}
	hosts := []netip.Addr{netip.MustParseAddr("192.0.2.1"), netip.MustParseAddr("2001:db8::1")}
	invite, err := o.invitation(hosts, 49000, server)
	if err != nil || !strings.HasPrefix(invite, "VP1:") || strings.Contains(invite, o.cfg.Token) {
		t.Fatal("unsafe QR")
	}
	var fields map[string]any
	if json.Unmarshal([]byte(invite[4:]), &fields) != nil || len(fields) != 4 || fields["pin"] != pin || fields["code"] != string(o.code[:]) || fields["port"] != float64(49000) || len(fields["hosts"].([]any)) != 2 {
		t.Fatal("wrong invitation")
	}
	code, err := qr.Encode(invite, qr.M)
	if err != nil {
		t.Fatal(err)
	}
	path, err := savePairPNG(code)
	if err != nil {
		t.Fatal(err)
	}
	f, err := os.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	if st, err := f.Stat(); err != nil || st.Mode().Perm() != 0600 {
		t.Fatal("wrong QR image permissions")
	}
	img, err := png.Decode(f)
	if err != nil || img.Bounds().Dx() != (code.Size+8)*code.Scale {
		t.Fatal("invalid PNG")
	}
	if strings.Count(terminalQR(code), "\n") != (code.Size+9)/2 {
		t.Fatal("incomplete terminal QR")
	}

	output, err := os.CreateTemp(dir, "log-*")
	if err != nil {
		t.Fatal(err)
	}
	defer output.Close()
	ctx, cancel := context.WithCancel(t.Context())
	cancel()
	if err := pairCommand(ctx, o.cfg, server, "127.0.0.1", 0, "", output); !errors.Is(err, context.Canceled) {
		t.Fatal("ignored cancellation")
	}
	files, err := filepath.Glob(filepath.Join(dir, "voiceportal-*.png"))
	if err != nil || len(files) != 1 || files[0] != path {
		t.Fatal("temporary QR survived cancellation")
	}
	data, err := os.ReadFile(output.Name())
	if err != nil || !strings.Contains(string(data), "Temporary PNG: ") || strings.ContainsAny(string(data), "\x1b█▀▄") || strings.Contains(string(data), o.cfg.Token) {
		t.Fatal("QR leaked to redirected output")
	}
}

func TestPairTerminalRejectsNonTTY(t *testing.T) {
	t.Setenv("TERM", "xterm")
	f, err := os.Open(os.DevNull)
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	if pairTerminal(f) {
		t.Fatal("treated a character device as a terminal")
	}
}
