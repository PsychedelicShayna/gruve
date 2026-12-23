package main

import (
	"context"
	"crypto/tls"
	"errors"
	"net"
	"net/netip"
	"slices"
	"strings"
	"sync"
	"time"
)

const maxPairHosts = 8

// Never advertise a route outside the configured audio listener. Loopback
// requires an explicit selection, useful for testing with port forwarding.
func (o *pairOffer) hosts(explicit string, local []netip.Addr) ([]netip.Addr, error) {
	host, _, err := net.SplitHostPort(o.cfg.Listen)
	bind, parseErr := netip.ParseAddr(host)
	if err != nil || host != "" && (parseErr != nil || bind.Zone() != "") {
		return nil, errors.New("pairing requires a numeric or wildcard audio listen address")
	}
	bind = bind.Unmap()
	if explicit != "" {
		local = nil
		for _, field := range strings.Split(explicit, ",") {
			addr, err := netip.ParseAddr(strings.TrimSpace(field))
			if err != nil {
				return nil, errors.New("use numeric addresses with -pair-host")
			}
			local = append(local, addr)
		}
	}
	var hosts []netip.Addr
	for _, addr := range local {
		addr = addr.Unmap()
		// The service uses Go's "tcp" and "udp", not family-specific
		// networks. On dual-stack Linux both wildcard spellings can bind
		// both families. Concrete binds must still match exactly.
		matches := host == "" || bind.IsUnspecified() || addr == bind
		if !matches || addr.Zone() != "" || !(addr.IsGlobalUnicast() || explicit != "" && addr.IsLoopback()) {
			if explicit != "" {
				return nil, errors.New("pairing address is unusable or outside the audio listener")
			}
			continue
		}
		if !slices.Contains(hosts, addr) {
			hosts = append(hosts, addr)
		}
	}
	if len(hosts) == 0 {
		return nil, errors.New("no usable pairing address, specify -pair-host")
	}
	if explicit != "" && len(hosts) > maxPairHosts {
		return nil, errors.New("choose up to eight pairing addresses")
	}
	// Preserve discovery order within each group. The phone tries the first
	// address immediately, so prefer routes that can also carry input.
	slices.SortStableFunc(hosts, func(a, b netip.Addr) int {
		if (o.inputPort(a) == 0) == (o.inputPort(b) == 0) {
			return 0
		}
		if o.inputPort(a) != 0 {
			return -1
		}
		return 1
	})
	return hosts[:min(len(hosts), maxPairHosts)], nil
}

func localPairAddresses() ([]netip.Addr, error) {
	interfaces, err := net.Interfaces()
	if err != nil {
		return nil, errors.New("cannot discover pairing interfaces")
	}
	var addresses []netip.Addr
	for _, iface := range interfaces {
		if iface.Flags&net.FlagUp == 0 || iface.Flags&net.FlagLoopback != 0 {
			continue
		}
		list, err := iface.Addrs()
		if err != nil {
			continue
		}
		for _, a := range list {
			if ip, ok := a.(*net.IPNet); ok {
				if addr, ok := netip.AddrFromSlice(ip.IP); ok {
					addresses = append(addresses, addr.Unmap())
				}
			}
		}
	}
	return addresses, nil
}

type pairListeners []net.Listener

func (listeners pairListeners) close() {
	for _, ln := range listeners {
		ln.Close()
	}
}

// Bind the same port on each advertised address, never on a wildcard.
func (o *pairOffer) listen(hosts []netip.Addr, port int, config *tls.Config) (pairListeners, uint16, error) {
	if port < 0 || port > 65535 || port == int(o.audioPort) {
		return nil, 0, errors.New("choose a separate TCP pairing port in 1–65535, or 0 for automatic")
	}
	var listeners pairListeners
	for _, addr := range hosts {
		endpoint := netip.AddrPortFrom(addr, uint16(port))
		if port != 0 && port == int(o.inputPort(addr)) {
			listeners.close()
			return nil, 0, errors.New("choose a separate port from the input listener")
		}
		ln, err := tls.Listen("tcp", endpoint.String(), config)
		if err != nil {
			listeners.close()
			return nil, 0, errors.New("cannot bind all pairing addresses, check -pair-host and -pair-port")
		}
		listeners = append(listeners, ln)
		port = ln.Addr().(*net.TCPAddr).Port
		if port == int(o.audioPort) || port == int(o.inputPort(addr)) {
			listeners.close()
			return nil, 0, errors.New("automatic port conflicts with service, retry pairing")
		}
	}
	return listeners, uint16(port), nil
}

// Shut down all losing handshakes as soon as the winning phone acknowledges.
// One shared connection limit bounds work across all advertised routes.
func (o *pairOffer) serve(ctx context.Context, listeners pairListeners) (result pairResult, err error) {
	ctx, cancel := context.WithCancel(ctx)
	var wg sync.WaitGroup
	slots := make(chan struct{}, 16)
	results := make(chan pairResult, 1)
	defer func() {
		cancel()
		listeners.close()
		wg.Wait()
		// Cancellation or a failed route can race the single winning
		// claim. Once all workers have stopped, prefer its actual outcome
		// over a generic error that might prompt an unsafe retry.
		if err != nil {
			select {
			case final := <-results:
				result, err = final, nil
			default:
			}
		}
	}()
	failed := make(chan struct{}, len(listeners))
	for _, ln := range listeners {
		wg.Go(func() {
			for {
				c, err := ln.Accept()
				if err != nil {
					failed <- struct{}{}
					return
				}
				select {
				case slots <- struct{}{}:
					wg.Go(func() {
						defer func() { <-slots }()
						stop := context.AfterFunc(ctx, func() { c.Close() })
						defer stop()
						if r := o.handle(c); r != pairIgnored {
							results <- r
						}
					})
				default:
					c.Close()
				}
			}
		})
	}
	timer := time.NewTimer(min(o.remaining(), time.Second))
	defer timer.Stop()
	for {
		select {
		case <-ctx.Done():
			return pairIgnored, ctx.Err()
		case <-failed:
			return pairIgnored, errors.New("pairing listener stopped")
		case r := <-results:
			return r, nil
		case <-timer.C:
			if remaining := o.remaining(); remaining > 0 {
				timer.Reset(min(remaining, time.Second))
				continue
			}
			o.mu.Lock()
			used := o.used
			o.mu.Unlock()
			if !used {
				return pairIgnored, errors.New("pairing expired after 90 seconds")
			}
			// Already redeemed. Its bounded write and receipt deadlines now
			// determine the outcome, even if the QR expired during delivery.
		}
	}
}
