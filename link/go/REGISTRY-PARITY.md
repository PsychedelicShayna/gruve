# Phone registry compatibility check

Run the same cases against the real Go registry and the Rust library. Build the
Rust development example in the Rust checkout, then run the test in the Go
checkout. Both commands start in their respective `apps/portal` directory.

```sh
cargo build --locked --manifest-path daemon/Cargo.toml --example phone_probe
```

```sh
PORTAL_RUST_PHONE_PROBE=/absolute/path/to/daemon/target/debug/examples/phone_probe \
  go test -race -count=10 -run '^TestPhoneRegistryParity$' .
```

The example runs in a child process with a private working directory. Each pair
of readers opens the same temporary file created by Go. The test checks the
shared and individual credential scopes, enrollment, removal, name and input
changes, invalidation across a file outage, file permissions, path safety and
the byte limit. During the live removal check, neither reader may refresh on a
new login. An old permit must remain invalid even after a file is restored.

The fixture has no server, desktop or audio dependencies. The probe should be
the trusted, locally built test example. No credentials or registry from an
installed service are needed. The cases cover Go-written registries and
selected invalid files. They do not establish equivalence for every hand-edited
JSON document.
