# Audio receiver comparison

Run from the Linux Go reference checkout. Build the Rust example from the
receiver checkout with `cargo build --locked --example audio_probe` in
`link`. Set `PORTAL_RUST_AUDIO_PROBE` to that executable's
absolute path. Only use a trusted build. The test passes disposable TLS
identities and synthetic credentials to it.

To include the Android packet encoder, use a Kotlin compiler and JDK 17.

```sh
fixture=$(mktemp -d)
client=../../apps/phone/app/src/main/java/dev/shayna/voiceportal
kotlinc "$client/PinnedTls.kt" "$client/SecureAudio.kt" ../testdata/SyntheticAudio.kt \
  -include-runtime -d "$fixture/audio.jar"
printf '#!/bin/sh\nexec "%s" -jar "%s"\n' "$(command -v java)" "$fixture/audio.jar" > "$fixture/audio"
chmod 700 "$fixture/audio"
export PORTAL_KOTLIN_AUDIO="$fixture/audio"
go test -race -count=10 -run '^TestReceiverAudioParity$' -v .
```

The full run has four cases, combining both receivers with Go and Kotlin
packet generation. Missing executables skip the corresponding cases.
A Go driver obtains grants over pinned TLS, sends synthetic packets over
loopback UDP and compares admitted sequence numbers, PCM lengths and digests.
It uses the phone encoder for the first grant in each Kotlin case, then
Go for renewal and takeover. Replay, late frames, retirement of an old
grant, competing senders and phone removal must agree. The Go receiver
writes into an anonymous pipe. Rust reports a digest through a private pipe.
No test opens a microphone, a desktop session or an audio server.
