# Vendored crates

## firered-vad 0.1.0

The published crate from crates.io, with archive checksum `0a963daa77aba6312fa7eac999bfda8f953da04356bdcdd6adbea1c81f234c69`. Upstream: <https://github.com/findit-studio/firered-vad>. The address in the crate's own `Cargo.toml` no longer works.

**Licence:** MIT or Apache-2.0. The bundled FireRedVAD model files are Apache-2.0. The licence texts and `THIRD_PARTY_NOTICES.md` are in the crate's directory.

**Left out:** the published `Cargo.lock`. Cargo ignores the lock file of a dependency; the versions used are in `hear/listener/Cargo.lock`.

**Changed here:** only `Cargo.toml`.

- `rust-version` is 1.88 instead of 1.95.
- The `ort` dependency turns off its default features and uses `pkg-config`, so it links the system's ONNX Runtime instead of downloading one.
