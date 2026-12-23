package main

import (
	"strings"
	"testing"
)

func TestInputConfigRejectsInvalidEntries(t *testing.T) {
	for _, tc := range []struct {
		key    string
		values []string
	}{
		{"input_listen", []string{
			"", " ", "127.0.0.1:47230,", ",127.0.0.1:47230", "127.0.0.1:47230,,127.0.0.2:47230",
			":47230", "0.0.0.0:47230", "[::]:47230", "[::ffff:0.0.0.0]:47230",
			"224.0.0.1:47230", "[ff02::1]:47230", "[::ffff:224.0.0.1]:47230",
			"phone.example:47230", "127.0.0.1", "127.0.0.1:0", "127.0.0.1:65536",
			"tcp://127.0.0.1:47230", "[fe80::1%eth0]:47230",
		}},
		{"input_allow", []string{
			"", " ", "phone.example,", ",phone.example", "phone.example,,203.0.113.20",
			"0.0.0.0", "::", "::ffff:0.0.0.0", "224.0.0.1", "ff02::1", "::ffff:224.0.0.1",
			"203.0.113.0/24", "fd7a::/64", "*", "*.example", "https://phone.example",
			"phone.example:47230", "phone.example/path", "phone@example", "phone name",
			".phone", "phone..example", "-phone.example", "phone-.example", "phone_example",
			"999.999.999.999", "[fd7a::1]", "fe80::1%eth0", strings.Repeat("a", 64) + ".example",
			strings.Repeat("abcd.", 51) + "example",
		}},
	} {
		for _, value := range tc.values {
			t.Run(tc.key+"/"+value, func(t *testing.T) {
				cfg := defaultConfig()
				if err := cfg.set(tc.key, value); err == nil {
					t.Fatalf("accepted invalid %s entry %q", tc.key, value)
				}
			})
		}
	}
}

func TestInputConfigValidatesEveryEnabledEntry(t *testing.T) {
	for _, tc := range []struct {
		name      string
		listeners []string
		peers     []string
	}{
		{"empty listeners", nil, []string{"phone.example"}},
		{"empty peers", []string{"127.0.0.1:47230"}, nil},
		{"second listener wildcard", []string{"127.0.0.1:47230", "0.0.0.0:47230"}, []string{"phone.example"}},
		{"second listener empty", []string{"127.0.0.1:47230", ""}, []string{"phone.example"}},
		{"second peer wildcard", []string{"127.0.0.1:47230"}, []string{"phone.example", "*"}},
		{"second peer empty", []string{"127.0.0.1:47230"}, []string{"phone.example", ""}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			cfg := defaultConfig()
			cfg.Input = true
			cfg.InputToken = fixtureInputToken
			cfg.InputListen = tc.listeners
			cfg.InputAllow = tc.peers
			if err := cfg.validate(); err == nil {
				t.Fatal("accepted invalid enabled input policy")
			}
		})
	}
}
