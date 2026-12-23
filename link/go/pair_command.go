package main

import (
	"context"
	"crypto/sha256"
	"crypto/tls"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/netip"
	"os"
	"strings"
	"syscall"
	"unsafe"

	"rsc.io/qr"
)

type pairInvitation struct {
	Hosts []string `json:"hosts"`
	Port  uint16   `json:"port"`
	Pin   string   `json:"pin"`
	Code  string   `json:"code"`
}

func (o *pairOffer) invitation(hosts []netip.Addr, port uint16, server *tls.Config) (string, error) {
	digest := sha256.Sum256(server.Certificates[0].Leaf.RawSubjectPublicKeyInfo)
	invite := pairInvitation{Port: port, Pin: hex.EncodeToString(digest[:]), Code: string(o.code[:])}
	for _, host := range hosts {
		invite.Hosts = append(invite.Hosts, host.String())
	}
	body, err := json.Marshal(invite)
	if err != nil {
		return "", errors.New("cannot create pairing invitation")
	}
	return "VP1:" + string(body), nil
}

// A character device can also be a log sink. Check the Linux terminal
// attributes before writing any QR modules to stdout.
func pairTerminal(out *os.File) bool {
	var attr syscall.Termios
	_, _, errno := syscall.Syscall(syscall.SYS_IOCTL, out.Fd(), syscall.TCGETS, uintptr(unsafe.Pointer(&attr)))
	return errno == 0 && os.Getenv("TERM") != "dumb"
}

// Two module rows per character. Set both colors so dark terminal themes
// do not invert the QR. Keep the standard four-module white quiet zone.
func terminalQR(code *qr.Code) string {
	var out strings.Builder
	for y := -4; y < code.Size+4; y += 2 {
		out.WriteString("\x1b[30;107m")
		for x := -4; x < code.Size+4; x++ {
			top, bottom := code.Black(x, y), code.Black(x, y+1)
			switch {
			case top && bottom:
				out.WriteRune('█')
			case top:
				out.WriteRune('▀')
			case bottom:
				out.WriteRune('▄')
			default:
				out.WriteByte(' ')
			}
		}
		out.WriteString("\x1b[0m\n")
	}
	return out.String()
}

func savePairPNG(code *qr.Code) (string, error) {
	f, err := os.CreateTemp("", "voiceportal-*.png")
	if err != nil {
		return "", errors.New("cannot create private pairing image")
	}
	_, writeErr := f.Write(code.PNG())
	if closeErr := f.Close(); writeErr != nil || closeErr != nil {
		os.Remove(f.Name())
		return "", errors.New("cannot save pairing image")
	}
	return f.Name(), nil
}

func pairCommand(ctx context.Context, cfg *config, server *tls.Config, explicit string, port int, name string, out *os.File) (err error) {
	if cfg.PhonesFile != "" {
		if _, err := readPhones(cfg.PhonesFile); err != nil {
			return err
		}
	} else if name != "" {
		return errNoPhones
	}
	var local []netip.Addr
	if explicit == "" {
		local, err = localPairAddresses()
		if err != nil {
			return err
		}
	}
	o, err := newPairOffer(cfg)
	if err != nil {
		return err
	}
	o.name = name
	hosts, err := o.hosts(explicit, local)
	if err != nil {
		return err
	}
	listeners, chosen, err := o.listen(hosts, port, server)
	if err != nil {
		return err
	}
	defer listeners.close()
	invite, err := o.invitation(hosts, chosen, server)
	if err != nil {
		return err
	}
	code, err := qr.Encode(invite, qr.M)
	if err != nil {
		return err
	}
	path, err := savePairPNG(code)
	if err != nil {
		return err
	}
	defer func() {
		if removeErr := os.Remove(path); removeErr != nil && !os.IsNotExist(removeErr) {
			err = errors.Join(err, errors.New("remove the temporary pairing image manually"))
		}
	}()
	access := "microphone"
	if cfg.Clipboard {
		access += ", clipboard"
	}
	if cfg.Input {
		access += ", input on allowed routes"
	}
	if cfg.PhonesFile == "" {
		access += " (shared credentials, no individual removal)"
	}
	result, err := func() (pairResult, error) {
		if pairTerminal(out) {
			defer io.WriteString(out, "\x1b[?1049l") // best effort even after a partial write
			if _, err := io.WriteString(out, "\x1b[?1049h\x1b[2J\x1b[H"+terminalQR(code)); err != nil {
				return pairIgnored, errors.New("cannot display pairing code")
			}
		}
		if _, err := fmt.Fprintf(out, "Scan in Voice Portal within 90 seconds. Keep this QR private.\nAccess: %s\nTemporary PNG: %s\nPairing on TCP port %d. Press Ctrl+C to cancel.\n", access, path, chosen); err != nil {
			return pairIgnored, errors.New("cannot display pairing instructions")
		}
		return o.serve(ctx, listeners)
	}()
	if o.phoneID != "" {
		fmt.Fprintln(out, "Phone ID", o.phoneID)
	}
	if err != nil {
		return err
	}
	switch result {
	case pairStoreFailed:
		return errors.New("could not register phone, check the registry and available space before retrying")
	case pairLocked:
		return errors.New("too many incorrect attempts, generate a fresh QR")
	case pairUnconfirmed:
		return errors.New("delivery unconfirmed, check your phone before retrying")
	case pairMicInput:
		_, err = fmt.Fprintln(out, "Paired microphone and input.")
	case pairMic:
		_, err = fmt.Fprintln(out, "Paired microphone. Input was unavailable on this route.")
	}
	if err != nil {
		return errors.New("phone paired, but cannot display confirmation")
	}
	return nil
}
