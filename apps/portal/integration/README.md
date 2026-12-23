# Phone access integration test

Build the receiver with phone management enabled in the source tree, and
install ZBar's `zbarimg` in your test environment. On Linux, from the receiver
directory, run

```sh
go build -o ./out/test-voiceportald .
PORTAL_TEST_BINARY="$PWD/out/test-voiceportald" go test -count=1 -v ./integration
```

The opt-in test starts two copies of that binary on ephemeral loopback ports.
It creates a disposable TLS identity and phone registry, decodes real invitations,
and sends synthetic silence through the encrypted audio path. Private test doubles
stand in for PipeWire and desktop automation. No real display, phone, microphone,
audio server, configuration or credentials are needed.

It checks that two individual registrations and shared credentials can coexist on
one IP, that removal disconnects live input and releases a held button, and
that both receivers reject revoked audio grants before their ordinary sender
timeout. Retiring shared access must disconnect a shared controller, release
its held button and leave an individually paired phone able to take over. If
the individual phone already controls input, retirement must leave it connected.
