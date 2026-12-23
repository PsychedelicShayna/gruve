# Pinned control and pairing compatibility

The Linux test runs the same client exchanges against the reference Go handlers
and a Rust library host. It generates fresh identities, temporary phone files
and ephemeral loopback endpoints. No service config, audio backend or desktop
is involved. The Rust example is a development fixture. It must be a trusted
local build, since it receives temporary test credentials.

From the Rust checkout's `apps/portal/daemon` directory, run
`cargo build --locked --example tls_probe`. In the Go reference's
`apps/portal` directory, set `PORTAL_RUST_TLS_PROBE` to the absolute path of
the resulting executable. Without that variable only the Go cases run.

To include the phone's JVM-compatible pin and wire readers, use the following
commands from the same Go checkout with Kotlin and Java on the path.

```sh
fixture=$(mktemp -d)
client=android/app/src/main/java/dev/shayna/voiceportal
kotlinc "$client/PinnedTls.kt" "$client/PortalProtocol.kt" "$client/KeyCatalog.kt" \
  testdata/PinnedHealth.kt -include-runtime -d "$fixture/health.jar"
printf '#!/bin/sh\nexec "%s" -jar "%s"\n' "$(command -v java)" "$fixture/health.jar" > "$fixture/health"
chmod 700 "$fixture/health"
export PORTAL_KOTLIN_HEALTH="$fixture/health"
go test -count=10 -race -run '^TestReceiverTLSParity$' -v .
```

Both hosts use a previously issued microphone credential to isolate delivery
from registration. The Kotlin check refuses a different pin before requesting
health with the right one. Go exercises both TLS versions, key scope, removal,
disabled health, partial pairing requests, spent offers and attempt limits.
The health comparison checks stable fields rather than uptime or full JSON
serialization. The test does not cover Android camera handling or UDP audio.

## Managed invitations

Set `PORTAL_RUST_MANAGED_PROBE` to a local build of the Rust `tls_probe`
with registration support. Run `go test -race -count=10 -run '^TestReceiverRegistration$' .`.
The test provisions a new registry per case, exercises allowed and denied
input routes and a missing acknowledgement, then uses Go to verify both
credentials belong to the same phone and remove that phone. No input
listener or device is opened. The probe writes only the supplied test file.
