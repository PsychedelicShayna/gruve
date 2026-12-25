# Dictation segments as events

Started with `--segments=each`, the local dictation engines print the text of each stretch of speech while the recording still runs. This library turns those lines into the events `text.segment` and `text.failed`, so that whatever follows a conversation can follow ordinary dictation too.

```rust
let mut segments = Segments::starting_at(SegId(1));
for line in engine_output {
    if let Some(event) = segments.event(&line) {
        publish(event);
    }
}
```

- Lines with the same `start_ms` are the same segment. Each one raises `rev`, and a higher `rev` replaces what came before.
- `final` becomes `last`. No words gives an empty text.
- `failed` becomes `text.failed`. A later line can still bring the text.
- Every other line of the engine gives nothing.

Times start again at zero in each recording. Begin each one with `Segments::starting_at(previous.next())`, so that no segment number is used twice.

```sh
cargo test
```
