# Workers

The assistant gives jobs away, so that it stays free to listen. This crate has the workers that do them.

**Nothing uses it yet.**

So far there is one kind, the **scout**. It looks things up on the Internet: "take a picture and find that thread". A scout is a NeoPi of its own with a model of its own. It gets the task and the pictures, works alone, and its last message is the report.

```rust
let scout = Scout::new(setup, move |news| /* Progress(line) or Ended { outcome, report } */);
scout.give(Job { task, pictures });   // more jobs wait, and know what the earlier ones found
drop(scout);                          // stops it at once, if the runtime goes on
```

## What it can reach

A page can say anything to a scout, and a model believes a lot. So three walls stand around it:

1. **Two tools.** It has NeoPi's `web_search` and `read`. If NeoPi gives it any other one, it is not started.
2. **GRUVE decides every call.** `read` also opens files, archives and databases, and several of them at once. A scout may only read one plain web address per call.
3. **A gate.** All connections go through [`converse/gate`](../gate/README.md), which lets none back to this PC or into your network, not even one that a page redirects.

What stays open:

- A page can try to make the scout tell something. It only knows its jobs, its reports and the pictures, but it could put that into an address or a search. The instructions forbid it, and nothing enforces that.
- If a page cannot be shown well, NeoPi also sends its address to `r.jina.ai`, which reads pages for others.
- Your own NeoPi settings count where GRUVE's say nothing, for example which search engine is used.
- A model that runs on this PC or at home has to be named in the setup. Pages can then lead the scout to that one address.

## Limits

- 15 minutes without a sign of life end a job. So does the 100th call, but gently: the scout is told to write its report, and has five minutes for that.
- After ten minutes without a job its NeoPi ends. With the next job a new one starts and is given the earlier jobs and reports to read. The pictures are not kept.

## Tests

Most tests play NeoPi's part. Two start the real program with a stand-in for the model and for the web. They cost nothing:

```sh
cargo test
NEOPI=npi-nightly cargo test --test real -- --ignored
```

They were run with NeoPi 19.1.1.
