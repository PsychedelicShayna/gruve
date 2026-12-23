# Voice Portal receiver

The Go executable still serves the Android app. This Rust library can decode
VPCT v1 control and VPCL v1 clipboard requests from an established TLS
stream. It writes VPCR v1 frames and VPCL status bytes. It opens no
sockets and has no desktop access. The independent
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

## Writing replies

`control::write_reply` takes the echoed opcode, status and an optional
serialized JSON object. The handler owns JSON serialization. Passing
`None` sends `{}`. A body over 16,384 UTF-8 bytes becomes Go's short
error object with status 4. `clipboard::write_reply` sends a single byte.
Keep the two status types separate. Code 6 means an unsupported control
operation on VPCR, or a successful copy followed by a failed paste on VPCL.

The transport must bound the whole frame with a deadline, flush buffered
writes, and close on failure. A partial reply makes delivery uncertain.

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

## Phone registry on Linux

`phones::Registry::open` reads the private v1 JSON written by Go or Rust. The
absolute, normalized path must name a regular file owned by the service
account with mode 0600. Its immediate parent must belong to the same
account and prohibit group and other writes. Use a trusted directory tree.
The final directory and file may not be symlinks. The read limit is 256 KiB
and the registry can contain up to 128 phones.

This reader targets canonical files from both writers. Hand-edited files
are not interchangeable. Rust rejects duplicate JSON keys, case variants
of field names and unpaired surrogate escapes that Go may accept. Both
reject positional arrays. Label checks follow Go 1.26's Unicode 15.0
printable categories, with a limit of 64 characters.

Only call `Registry::legacy()` if the host deliberately has no registry.
A configured file that fails to open must prevent service startup. Share a
registry across listeners and pass the listener's own shared token and scope
to `authorize`. Authentication refreshes from disk. Keep each returned permit
with its session, check `is_valid` before delivering effects and use
`wait_revoked` to wake idle handlers. Scope authorization remains the
handler's responsibility. Compare generations to isolate phones at the same
IP, including phones sharing a network address with the legacy credential.

Keep the guard from `Registry::watch` alive or drive `reload` from the host's
event loop. The guard watches directory changes and rechecks every 250 ms
even without inotify. Dropping the guard stops and joins that worker.
A failed reload revokes every permit, including shared access. A name change
keeps existing permits alive. Removal or a verifier change invalidates both
scopes for that phone. Restoring a file cannot revive an invalidated permit.

The `phone_probe` Cargo example is a development fixture. Use only temporary
registries and synthetic credentials. It reads test commands from stdin and
prints opaque handle numbers and public IDs. It has no listening socket.

See [registry writes](REGISTRY-WRITES.md) for the host API and Go interoperability test.
