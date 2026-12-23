# Voice Portal receiver

The Go executable still serves the Android app. This Rust library can decode
VPCT v1 control and VPCL v1 clipboard requests from an established TLS
stream. It writes VPCR v1 frames and VPCL status bytes. Its TLS endpoint
serves host-supplied connections without binding a listener or performing
desktop operations. The independent Cargo workspace lets contributors
test the port with just this directory and the shared fixtures.

Run these checks on Linux from `apps/portal`.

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

## TLS host boundary on Linux

The host constructs a `tls::Endpoint` with a Rustls crypto provider, the
verified certificate chain and its matching private key. The host checks
key permissions and certificate validity before use. The phone must pin
the SHA-256 of the server's DER SubjectPublicKeyInfo before transmitting
application data. Keep using the provisioned identity from Go. The Rust
handler uses TLS 1.2 or 1.3, disables session resumption and installs no
global provider. Only the disposable test harnesses use the ring TLS provider.

The host owns listening, concurrency limits, shutdown and any worker pool.
Dispatch each accepted connection promptly to a blocking worker. Keep
health and issuance callbacks bounded. The absolute socket deadlines
apply to network I/O, including fragmented TLS records. They cannot
interrupt a blocking callback. A control connection has four seconds
for the handshake, then two seconds for one request and reply.

* `Endpoint::serve_control` authorizes health against the registry using
  the shared audio token. Return an object from the injected callback, or
  supply no callback to disable health. Audio grants and clipboard writes
  remain disabled. Input requests require a different listener.
* `Endpoint::offer` creates one 90-second invitation for all selected
  routes. Put `Offer::code()` only in the private QR. Dispatch pairing
  sockets to that single shared offer. Handshake and redemption share
  four seconds. Stop admitting connections when `accepting()` is false.
  Let any claimed exchange finish its two-second write and five-second
  receipt window.
* `Offer::serve` gives the issuer the accepted socket's local and peer
  addresses, in that order. Check the input endpoint and peer allow-list
  before issuing input credentials. Persist any new credentials before
  returning. An issuance failure or lost receipt spends the invitation.
  Never resend credentials on an uncertain outcome.

`tls_probe` is a development fixture. It listens on two ephemeral loopback
ports and returns a synthetic health report and a supplied test credential.
Its listener remains open after lockout or redemption to test rejections.
Use a private pipe, temporary identities and a disposable registry. With
`--issue` or `--issue-mic` the fixture writes that registry using
`Offer::register`. It never opens an input listener.

Check the proposed name with `phones::valid_registration_name` before
creating an invitation. For per-phone pairing, pass `Offer::register` the same managed registry
used for authentication. Provide the configured audio port, label (empty
for an automatic name), shared audio credential and optional input policy.
Use the validated input listeners and the same bounded peer check used by
the input server. A denied peer or mismatched route receives only audio.
Storage failures and missing receipts spend the invitation. The host gets
the public ID on uncertain delivery and can reconcile through the roster.
A legacy registry cannot issue a managed credential.

See [registry writes](REGISTRY-WRITES.md) for the host API and Go interoperability test.

## Encrypted audio on Linux

Give each source one `audio::Sessions` table. Enable VPCT audio grants
explicitly with `Endpoint::serve_control_with_audio` and share that table
with one UDP loop. The default control handler still disables grants. The
UDP implementation uses ring for AES-256-GCM and the operating system RNG.
Call `Sessions::purge` on a maintenance timer to release expired or revoked
slots during quiet periods. Every packet and new grant checks validity too.

Read into at least `audio::MAX_PACKET + 1` bytes so a truncated oversized
datagram cannot look valid. Give `Sessions::open` the actual datagram slice,
source IP and current monotonic time. Discard the buffer on any error.
Authenticate and admit in arrival order with one `SenderGate` per source.
The gate suppresses frames below each session's highest authenticated
sequence, even if a competing sender blocked that higher sequence. This
intentionally tightens Go behavior during a takeover. The gate holds the
active address and credential for two seconds after the last admitted
frame, unless revoked first. Deliver only admitted frames. Check
`Frame::pcm` at delivery and drop the frame if
it returns `None`. Avoid queuing raw samples across a revocation boundary.

A new grant replaces any pending grant for the same phone and IP. The
current key stays valid until the first authenticated replacement packet.
A session expires after ten minutes. Sequence numbers must never wrap.

`audio_probe` shares an ephemeral loopback port for TCP control and UDP.
Supply temporary PEM certificate and key paths and a test registry path
(or `-` for legacy), then one hex-encoded disposable audio token via a pipe.
The fixture emits one digest or rejection per datagram. It never opens
an audio device.

### Handing audio to PipeWire

A host creates one `audio::output::Receiver` per UDP source, borrowing the
same `Sessions` used for TLS grants. Pass the configured latency cap (20 ms
through two seconds, 150 ms by default in Go). Feed it a single receive loop
with a `MAX_PACKET + 1` byte buffer, the actual packet slice, sender address,
monotonic time and a `PcmOutput`. Only authenticated foreground frames reach
the output. The example uses a digest in place of a sound server.

For PipeWire, the host owns module-pipe-source, the private runtime directory
and node monitoring. Open the provisioned FIFO with `PipeWireFifo::open`.
Supply a nonblocking callback that reads cached demand. Running means true,
idle or suspended means false. Unknown node state or a dead monitor must be
an error. Keep the runtime directory private to the service account. The
adapter never removes files, unloads modules, starts commands or sets signals.

Use `receive_observed` for the phone health screen. Its callback receives
the peer, sequence and borrowed PCM of every admitted frame before checking
demand. Update receipt time, recent totals and requested levels there.
Count `Late` separately. Count `Rejected` and `Skipped` in `rejected_total`.
The observer normalizes IPv4-mapped addresses. Normalize the TLS health
peer IP with `to_canonical` before comparing it with UDP receipts. Demand errors with kind
`BrokenPipe` become `Other` so that only writer loss triggers reconnect.
Record each delivery result in the host. An idle node gets no PCM. A full
pipe or a frame that would exceed the latency limit drops the whole frame.
On broken pipe, discard the writer and use a host timer to retry open (Go
retries every 50 ms for up to five seconds). Keep the receiver and grants.
While detached, keep feeding `receive_observed` a temporary sink with
`demanded() == Ok(false)` to maintain sender ownership and phone receipts.
Report detached output to health separately from an idle consumer. Never replay
failed writes. If the demand monitor fails, surface the error to the host.

## Dedicated input sessions on Linux

Construct one `input::Service` for all listeners on a desktop. Give it a
shared registry, the **input** token, a source allow-list callback and
a sink factory. Resolve allowed sources in the host and fail closed on
unknown peers. Dispatch each accepted input connection to a bounded
worker running `Endpoint::serve_input`. Keep the registry watcher alive.
Call `Service::stop` to interrupt the current session, then join the
workers. A stopped service cannot be reused.

Only an authorized OPEN may reserve the sink. Its exact token applies to
every subsequent frame. The session reads one request at a time with a
three-second idle timeout. Each reply gets a fresh two-second timeout.
Relative motion remains unmerged in this port. Revocation shuts down the
active socket even during a partial frame. The service checks the permit
between four-scalar text groups and stops typing on TCP disconnect or the
phone's text budget of three seconds plus 20 milliseconds per UTF-8 byte.
An operation already dispatched may finish.

The host returns a fresh synchronous `input::Sink` per session. The OPEN
response preserves Go's X11 contract. The host must confirm X11 capability
before enabling that listener. Bound each callback, including releases,
and return success only after the adapter has confirmed completion. Check
configured actions by name and never evaluate incoming text as commands.
The library tracks logical buttons and key IDs, with their original
modifiers. The adapter owns physical key mappings, modifier references,
busy arbitration with clipboard commands, and actual release acknowledgments.
It must refuse unsafe combinations for the current keyboard layout.

Every initialized session calls `Sink::release` before relinquishing its
slot, including on disconnect, dispatch error or panic unwind. CLOSE
succeeds only after confirmed cleanup. A release error or panic during
the active session latches admission closed. The host can distinguish
`ServiceState::ReleaseUnconfirmed` from an intentional stop using
`Service::state`. Create a fresh service only
once the host has verified the desktop is safe. Holds can
include an uncertain click or press, even on a busy response. Release
only physical inputs known to be owned by the adapter,
including any transient downs inside the adapter. Never replay actions.
In-process cleanup alone cannot handle a killed receiver. Use a separate
owner for the physical sink. A hung or killed owner still needs host recovery.

`input_probe` uses a synthetic sink and ephemeral IPv4 loopback. It accepts
temporary certificate, key and test registry paths, then reads one test
input token from a private pipe. Its output reports the port and logical
release counts only. No platform input tools are invoked.

### Independent input ownership

For each approved OPEN, the host can create a fresh private
`UnixStream::pair()`. Give one end to `input::guard::GuardClient::connect`
in the receiver. The other end goes to `input::guard::serve` in a separate
process that owns the real sink and survives receiver loss. Run the owner
in an independent unit or scope, outside the receiver's group shutdown.
A child killed alongside its parent cannot release anything. Drop unused
descriptor copies in both processes. Keep the same allow-list on both ends.
Never accept an external connection for this channel. It has no separate
authentication and carries private text. The host creates, supervises and
reaps processes. This library installs no signal handlers.

Each operation uses the VPCT opcode and body with a one-byte local length
(up to 64 bytes). No phone credential is sent. A single status byte confirms
completion. The receiver waits up to two seconds for each acknowledgment.
The owner's health check, dispatch and any cleanup together must finish
well within that two-second budget. A receiver lost during dispatch may
cause a reply error even if cleanup succeeded. Reconcile on every error.
Idle checks renew the guard lease. A seven-second read timeout also bounds
inactivity when another process accidentally keeps a descriptor open.
The owner independently tracks uncertain holds before dispatch, including
the original modifiers. CLOSE and dispatch failure are acknowledged only
after cleanup. EOF, partial messages, malformed requests and timeout also
trigger cleanup. A missing acknowledgement is never retried.

The host must prevent overlapping owners across restarts, confirm the prior
owner completed successfully and reconcile any uncertain state before
allowing another session. This protects against loss of the receiver while
the owner and desktop survive. It cannot repair a crashed or hung desktop
adapter. The test uses a separate disposable receiver process and a fake
sink. No desktop commands or real key events are needed.

## VPCL host adapter on Linux

Opt in with `Endpoint::serve_control_with_clipboard`. VPCT still shares
the audio listener. The existing control entry points keep VPCL disabled.
Use the audio credential for VPCL. After the initial magic, the remaining
header and body have ten seconds. The final status write has five seconds.
Bound accepted workers in the host and keep the registry watcher active.

Share one `clipboard::Service` per desktop. Choose a concrete default paste
method and supply a synchronous `clipboard::Backend`. A request reads at
most 1 MiB of NUL-free UTF-8. Under one transaction lock the receiver
rechecks the permit, copies, then performs the selected chord or types
the text. Typing is limited to 4096 bytes after copying. Every group of
at most 32 Unicode scalar values gets a new permit check. The receiver
stops starting groups after 30 seconds. A running command may finish.
A denied request before copying returns status 2. Failed copy returns 5.
After a successful copy, canceled or failed paste returns 6. Never retry
an uncertain paste automatically.

The host should run each input command through `Service::try_input` and
use `Service::release_input` for release-only cleanup. Never re-enter this
service from a callback. Releases bypass the clipboard transaction lock
and take priority at a completed command boundary. They can run during
copy, so copy must never synthesize input. Bound copy to ten seconds and
each physical group, input command and release to two seconds in the
adapter. A blocking host callback cannot be interrupted by a socket timer.
Both the host and backend must keep clipboard contents out of diagnostics.

`clipboard_probe` is a single-connection-at-a-time private fixture. A pipe
drives synthetic copy and paste callbacks and reports operation counts
only. It has no system clipboard integration.
