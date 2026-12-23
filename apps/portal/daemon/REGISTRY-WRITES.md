# Registering phones from a host

The library's `phones` module uses Go's version-1 registry. The host supplies an
absolute path under a trusted configuration directory owned by the service
account. Initialize it once with `init`. An existing registry is never replaced
by initialization. A missing or unreadable registry is an error for all edits.

Call `issue` only after an invitation has been claimed. It issues an audio
credential. Supply the configured shared input credential only when the local
listener and remote peer are eligible for input. Otherwise pass `None`. Send
the result only to the claiming phone over the pinned TLS connection. Do not
print or persist the returned credentials. The caller owns invitation expiry,
the attempt limit, routing, TLS, admission and acknowledgement.

The directory lock is the same advisory lock used by Go. Updates use the
checked directory descriptor for reads, temporary creation and publication.
The writer syncs the new private file before replacing the old one, then syncs
the directory. Lock acquisition may wait one second, so run edits outside any
audio or UI callback. If an issuance is unconfirmed, use the
public ID in `IssueError::Unconfirmed` to reconcile the entry with `list`.
If the phone misses its reply, use the ID returned by `issue`. Names may
repeat, so check the ID before removing a stale registration. `rename` and
`remove` use public IDs. None of these operations changes the shared access
policy.

For the cross-language test, build a Go reference with the phone registry
commands (`-init-phones`, `-list-phones`, `-name-phone` and `-remove-phone`).
A checkout containing just the Rust port may predate that Go change. Set
`PORTAL_GO_REFERENCE` to the absolute path of the resulting executable.

```sh
cargo test --offline --locked --test phone_writer -- --include-ignored
```

This test gives the Go administration commands a temporary config, uses both
implementations to edit the same file, compares their public listings and
checks the original Rust permit across changes. No live service is needed.
