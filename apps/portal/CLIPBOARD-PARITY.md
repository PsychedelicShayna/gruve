# Compare VPCL receivers

Run the Linux comparison with a matching Rust receiver checkout containing
the `clipboard_probe` example. In that checkout build the example from
`apps/portal/daemon`.

```sh
cargo build --locked --example clipboard_probe
export VOICEPORTAL_RUST_CLIPBOARD_PROBE="$PWD/target/debug/examples/clipboard_probe"
```

In the same shell run the comparison from the Go checkout's `apps/portal`.

```sh
go test -race -count=10 -run '^TestReceiverClipboardParity$' .
```

The fixture generates a disposable TLS identity and phone registry, pins
the server public key and opens only ephemeral IPv4 loopback sockets.
The Go and Rust backends count operations in memory. No desktop commands
run. The corpus exercises each paste method, rejection before reading
payloads, typed Unicode groups, both failure stages, and phone removal
between successful copy and paste. The test skips when the probe path is
unset. Supply only a trusted local build.
