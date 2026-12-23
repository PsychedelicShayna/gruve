// voiceportald exposes a phone's microphone, streamed over UDP, as a PipeWire
// virtual source via module-pipe-source. See README.md.
package main

import (
	"context"
	"crypto/sha256"
	"crypto/tls"
	"flag"
	"fmt"
	"net"
	"net/netip"
	"os"
	"os/signal"
	"syscall"
	"time"
)

func logf(format string, args ...any) {
	fmt.Fprintf(os.Stderr, "voiceportald: "+format+"\n", args...)
}

// Only called in the short-lived pairing process. A disconnected TCP
// client can generate SIGPIPE too. Treat a broken stdout as a write
// error so deferred cleanup still removes the private image.
func pairingContext() (context.Context, context.CancelFunc) {
	signal.Ignore(syscall.SIGPIPE)
	return signal.NotifyContext(context.Background(), syscall.SIGINT, syscall.SIGTERM, syscall.SIGHUP)
}

func main() {
	cfgPath := flag.String("config", defaultConfigPath(), "path to key=value config file")
	clipOnly := flag.Bool("clipboard-only", false, "run only the clipboard control listener: no PipeWire source, no UDP audio (for testing)")
	initTLS := flag.String("init-tls", "", "create a new private TLS identity in this directory and print its public pin")
	checkConfig := flag.Bool("check-config", false, "validate config and TLS identity without opening listeners or changing the desktop")
	pair := flag.Bool("pair", false, "pair one phone over a temporary TLS listener without starting the service")
	pairHost := flag.String("pair-host", "", "comma-separated numeric addresses for -pair (default: discover local addresses)")
	pairPort := flag.Int("pair-port", 0, "separate TCP port for -pair (default: automatic)")
	pairName := flag.String("pair-name", "", "label for a newly paired phone")
	initPhones := flag.String("init-phones", "", "initialize an owner-only registry at this absolute path")
	listPhones := flag.Bool("list-phones", false, "list enabled phone credentials without secrets")
	namePhone := flag.String("name-phone", "", "rename a phone: -name-phone ID NAME")
	removePhone := flag.String("remove-phone", "", "revoke a paired phone by ID")
	retireShared := flag.Bool("retire-shared", false, "stop accepting legacy shared credentials")
	flag.Parse()
	var admin string
	modes := 0
	pairOption := false
	flag.Visit(func(f *flag.Flag) {
		switch f.Name {
		case "init-phones", "list-phones", "name-phone", "remove-phone", "retire-shared":
			admin = f.Name
			modes++
		case "init-tls", "pair", "check-config", "clipboard-only":
			modes++
		case "pair-host", "pair-port", "pair-name":
			pairOption = true
			if f.Name == "pair-host" && *pairHost == "" {
				logf("empty -pair-host, specify an address or omit the flag for discovery")
				os.Exit(2)
			}
			if f.Name == "pair-name" && !validPhoneName(*pairName) {
				logf("choose 1–64 printable characters without surrounding whitespace")
				os.Exit(2)
			}
		}
	})
	if admin != "" {
		args := 0
		if admin == "name-phone" {
			args = 1
		}
		if modes != 1 || flag.NArg() != args || (admin == "list-phones" && !*listPhones) || (admin == "retire-shared" && !*retireShared) {
			logf("use one phone management command at a time, with optional -config")
			os.Exit(2)
		}
	}
	if admin == "" && flag.Arg(0) == "pair" || pairOption && !*pair || *pair && (modes != 1 || flag.NArg() != 0) {
		logf("use -pair by itself with optional -config, -pair-name, -pair-host and -pair-port")
		os.Exit(2)
	}
	if admin == "init-phones" {
		if err := changePhones(*initPhones, nil); err != nil {
			logf("%v", err)
			os.Exit(2)
		}
		return
	}
	if *initTLS != "" {
		pin, err := provisionIdentity(*initTLS)
		if err != nil {
			logf("identity: %v", err)
			os.Exit(2)
		}
		fmt.Printf("tls_cert=%s/server-cert.pem\ntls_key=%s/server-key.pem\nserver_pin=%s\n", *initTLS, *initTLS, pin)
		return
	}

	cfg, err := loadConfig(*cfgPath)
	if err != nil {
		if *pair {
			logf("cannot load pairing configuration")
		} else {
			logf("config: %v", err)
		}
		os.Exit(2)
	}
	if admin != "" {
		id := *removePhone
		if admin == "name-phone" {
			id = *namePhone
		}
		if err := managePhones(cfg.PhonesFile, admin, id, flag.Arg(0), os.Stdout); err != nil {
			logf("%v", err)
			os.Exit(2)
		}
		return
	}
	token, _ := tokenField(cfg.Token)

	// `voiceportald paste [method]` pastes the current clipboard into the
	// focused window, for binding to a hotkey. It is a separate process and
	// does not talk to a running daemon.
	if flag.Arg(0) == "paste" {
		os.Exit(pasteCommandMain(&cfg, flag.Arg(1)))
	}
	tlsConfig, err := serverTLS(&cfg)
	if err != nil {
		if *pair {
			logf("pairing requires a valid TLS identity, check -check-config")
		} else {
			logf("secure transport: %v", err)
		}
		os.Exit(2)
	}
	if *pair {
		ctx, stop := pairingContext()
		err := pairCommand(ctx, &cfg, tlsConfig, *pairHost, *pairPort, *pairName, os.Stdout)
		stop()
		if err != nil {
			logf("pairing: %v", err)
			os.Exit(1)
		}
		return
	}
	if *checkConfig {
		if cfg.PhonesFile != "" {
			if _, err := readPhones(cfg.PhonesFile); err != nil {
				logf("%v", err)
				os.Exit(2)
			}
		}
		pin := sha256.Sum256(tlsConfig.Certificates[0].Leaf.RawSubjectPublicKeyInfo)
		fmt.Printf("configuration valid; server_pin=%x\n", pin)
		return
	}

	if *clipOnly {
		cfg.Clipboard = true
	}
	control := newClipServer(&cfg, token, newDesktop(&cfg))
	phones, stopPhones, err := watchPhones(cfg.PhonesFile, control.sessions.purgeRevoked)
	if err != nil {
		logf("%v", err)
		os.Exit(2)
	}
	defer stopPhones()
	control.phones = phones
	stopKeys := control.sessions.maintain()
	defer stopKeys()
	var controlReady bool
	{
		ln, err := tls.Listen("tcp", cfg.Listen, tlsConfig)
		if err != nil {
			logf("TLS control listen: %v", err)
			os.Exit(1)
		} else {
			controlReady = true
			defer ln.Close()
			go control.serve(ln)
			logf("control: tcp %s health=%t clipboard=%t", ln.Addr(), cfg.Health, cfg.Clipboard)
		}
	}
	if cfg.Input {
		input := newInputServer(control)
		defer input.close()
		for _, endpoint := range cfg.InputListen {
			ln, err := tls.Listen("tcp", endpoint, tlsConfig)
			if err != nil {
				control.health.fail("input", err)
				logf("input listen %s: %v", endpoint, err)
				continue
			}
			// Listener defers run before the shared session owner is closed.
			defer ln.Close()
			go input.serve(ln)
			logf("input: pinned TLS tcp %s, allowed overlay peers %v", ln.Addr(), cfg.InputAllow)
		}
	}
	sig := make(chan os.Signal, 1)
	signal.Notify(sig, syscall.SIGINT, syscall.SIGTERM)
	defer signal.Stop(sig)
	if *clipOnly {
		if !controlReady {
			logf("clipboard-only needs a reachable control listener and token")
			os.Exit(2)
		}
		<-sig
		return
	}
	src, err := openPipeSource(&cfg)
	if err != nil {
		control.health.fail("fifo", err)
		control.health.state("", "failed", "failed")
		logf("source: %v", err)
		if !controlReady {
			os.Exit(1)
		}
		<-sig
		return
	}
	defer src.close()
	control.health.state("", "", "ready")
	logf("source %q loaded as module %s, fifo %s", cfg.SourceName, src.module, cfg.Fifo)
	conn, err := net.ListenPacket("udp", cfg.Listen)
	if err != nil {
		control.health.fail("udp", err)
		control.health.state("failed", "failed", "")
		logf("listen: %v", err)
		if !controlReady {
			os.Exit(1)
		}
		<-sig
		return
	}
	defer conn.Close()
	control.health.state("listening", "running", "")
	logf("listening on %s for %d Hz %d ch s16le", conn.LocalAddr(), cfg.Rate, cfg.Channels)
	done := make(chan error, 1)
	go func() { done <- run(conn, src, &cfg, &control.sessions, control.health) }()
	select {
	case <-sig:
		conn.Close()
		<-done
	case err := <-done:
		// Exit non-zero so systemd (Restart=on-failure) brings audio back,
		// instead of serving health for a source that will never recover.
		control.health.fail("udp", err)
		control.health.state("", "failed", "")
		logf("audio stopped: %v; exiting for restart", err)
		conn.Close()
		src.close()
		os.Exit(1)
	}
}

// pasteCommandMain implements `voiceportald paste [method]`.
func pasteCommandMain(cfg *config, name string) int {
	method := cfg.PasteMethod
	if name != "" {
		m, err := parsePasteMethod(name)
		if err != nil {
			logf("paste: %v", err)
			return 2
		}
		method = m
	}
	srv := newClipServer(cfg, [tokenLen]byte{}, newDesktop(cfg))
	if err := srv.pasteNow(method); err != nil {
		logf("paste %s: %v", method, err)
		return 1
	}
	return 0
}

// stats is reset on every log line.
type stats struct {
	frames, bytes, dropped, late, rejected, noConsumerFrames int
}

func run(conn net.PacketConn, src *pipeSource, cfg *config, sessions *audioSessions, health *healthState) error {
	const peerTimeout = 2 * time.Second
	maxBuffered := int(cfg.MaxBuffer.Seconds() * float64(cfg.bytesPerSecond()))

	var (
		buf         = make([]byte, maxDatagramLen)
		peer        netip.AddrPort
		peerText    string
		lastSession [16]byte
		owner       *phonePermit
		lastSeen    time.Time
		lastSeq     uint32
		st          stats
		nextLog     = time.Now().Add(cfg.StatsEvery)
	)

	for {
		n, addr, err := conn.ReadFrom(buf)
		if err != nil {
			return err
		}
		now := time.Now()
		if cfg.StatsEvery > 0 && now.After(nextLog) {
			if st.frames > 0 || st.rejected > 0 || st.dropped > 0 || st.late > 0 || st.noConsumerFrames > 0 {
				logf("peer=%s frames=%d bytes=%d dropped=%d late=%d rejected=%d no_consumer_frames=%d output=%s", peer, st.frames, st.bytes, st.dropped, st.late, st.rejected, st.noConsumerFrames, health.outputState())
			}
			st = stats{}
			nextLog = now.Add(cfg.StatsEvery)
		}

		fr, err := sessions.open(buf[:n], addr, cfg.Rate, cfg.Channels, now)
		if err != nil {
			if st.rejected == 0 {
				logf("rejected datagram from %s: %v", addr, err)
			}
			st.rejected++
			health.count("rejected")
			// Count stale grants without hiding a real output failure.
			if err != errAudioAuth {
				health.fail("udp", err)
			}
			continue
		}
		if len(fr.payload) == 0 {
			health.count("rejected")
			continue
		}

		// One phone at a time: a new sender takes over only once the current
		// one has gone quiet, so two phones never interleave into one stream.
		udp, isUDP := addr.(*net.UDPAddr)
		if !isUDP {
			return fmt.Errorf("audio requires a UDP socket")
		}
		endpoint := udp.AddrPort()
		from := netip.AddrPortFrom(endpoint.Addr().Unmap(), endpoint.Port())
		if from != peer || owner != fr.owner {
			if owner.valid() && now.Sub(lastSeen) < peerTimeout {
				st.rejected++
				health.count("rejected")
				continue
			}
			logf("stream from %s", from)
			peer, peerText, owner = from, from.String(), fr.owner
		}
		if fr.session != lastSession {
			lastSeq, lastSession = fr.seq, fr.session
		} else if fr.seq <= lastSeq {
			st.late++
			health.count("late")
			continue
		}
		lastSeen = now

		lastSeq = fr.seq
		health.accept(peerText, fr.seq, fr.payload, now)

		demanded, err := src.hasDemand()
		if err != nil {
			return fmt.Errorf("source demand: %w", err)
		}
		if !demanded {
			st.noConsumerFrames++
			health.count("no_consumer")
			continue
		}

		// Latency cap: if the module is not draining fast enough (clock drift,
		// burst after a stall), drop rather than let the FIFO fill up.
		q, err := src.buffered()
		if err != nil {
			if err := reopenFifo(src, health, "size", err); err != nil {
				return err
			}
			continue
		}
		if q+len(fr.payload) > maxBuffered {
			st.dropped++
			health.count("dropped")
			continue
		}
		if !fr.owner.valid() {
			continue
		}
		ok, err := src.write(fr.payload)
		if err != nil {
			if err := reopenFifo(src, health, "write", err); err != nil {
				return err
			}
			continue
		}
		if !ok {
			st.dropped++
			health.count("dropped")
			continue
		}
		st.frames++
		health.count("written")
		st.bytes += len(fr.payload)
	}
}

// reopenFifo recovers from a FIFO error (normally EPIPE when PipeWire re-creates
// the source node) by reopening our write end. The frame that failed is lost.
func reopenFifo(src *pipeSource, health *healthState, op string, cause error) error {
	logf("fifo %s: %v; reopening", op, cause)
	health.fail("fifo", cause)
	health.state("", "", "failed")
	if err := src.reopen(); err != nil {
		return fmt.Errorf("fifo %s: %v; reopen: %w", op, cause, err)
	}
	logf("fifo reopened")
	health.state("", "", "ready")
	return nil
}
