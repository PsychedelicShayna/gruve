# Voice Portal receiver

The Go executable still serves the Android app. This Rust library can decode
VPCT v1 control and VPCL v1 clipboard requests from an established TLS
stream. It opens no sockets and has no desktop access. The independent
Cargo workspace lets contributors test the port with just this directory and
the shared fixtures.

Run these checks from `apps/portal`.

```sh
go test -race ./...
cargo test --locked --manifest-path daemon/Cargo.toml
```

The Rust tests share `testdata/portal-vectors.txt` and
`testdata/clipboard-vectors.txt` with Go and Android.
They also check where parsing stops. A rejected header must leave the body
unread. The caller must close that connection. A valid request must leave the
next frame intact, including when the phone sends several keys in one write.

## Migration sequence

1. Match Go's request decoder. Keep frame validation separate from operation
   policy. For example, a well-formed key request still needs an authorized
   input session, a known key and valid modifiers.
2. Match the clipboard decoder against the Android encoder. Add VPCR
   replies for control and one-byte statuses for clipboard. Check both
   with the Android readers.
3. Serve health on a private test endpoint using a test certificate,
   the existing pin format, timeouts and separate input credentials. Test
   the current Android client against both implementations before adding
   desktop effects.
4. Port the VPRT v2 receive path. Verify Android packets, key renewal,
   expiry and replay protection against the shared vectors and Go tests.
   Feed synthetic PCM into a private pipe to measure latency, drops and
   recovery after the reader disconnects.
5. Integrate PipeWire demand and FIFO recovery. Port clipboard and input
   separately, testing held-button cleanup and reconnects on a private
   display. A reconnect must never replay a command with an uncertain result.
6. Make the Rust service opt-in only after the installed client can switch
   between servers without changing its saved settings. Preserve the Go
   binary and configuration for rollback through the transition.
