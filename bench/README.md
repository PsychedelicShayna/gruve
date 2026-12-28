# gruve-bench

Times dictation from the key press that stops recording until the text is handed over, and says where the time went. Times speech from the key press to the first sound. The cloud providers are local stand-ins, so a run is repeatable, costs nothing and needs no keys.

## Compare the direct cleanup filter

The separate two-file C++23 example in `bench/cleanup` measures how much startup time remains once GRUVE reads a local key and calls Luna directly. It uses the system libcurl, OpenSSL and nlohmann/json headers. It has no installation step. Build it into a private directory alongside the same instructions as your Python test.

```sh
trial=$(mktemp -d)
make -C bench/cleanup BIN="$trial/10-cleanup"
cp shape/filters/examples/presets/cleanup-luna/system-prompt.md "$trial/"
```

For an **offline** test, replay an existing synthetic Responses event stream with `"$trial/10-cleanup" --replay events.sse < example.txt`. This reads neither a key nor the network. Plain invocation sends its input and prompt to OpenAI using the stored API key and priority billing. Set `CLEANUP_TIMINGS=1` for timing data on stderr. Elapsed milliseconds begin at entry to the program. For startup and exit overhead, time the whole process as well.

In an actual pipeline, keep only one executable in a cleanup folder. Otherwise both filters may run and bill for the same transcript.

## Run it

```sh
cd bench
cargo build --release
./target/release/gruve-bench dictation --variant now=.. --silero silero-v6.2.onnx --out result.json
./target/release/gruve-bench check result.json --budget budget.json

./target/release/gruve-bench speech --variant now=.. --out speech.json
./target/release/gruve-bench check speech.json --budget speech-budget.json
```

It needs Linux with user namespaces, `unshare`, `ip`, `tc` with the netem scheduler, `mount` and the system's certificate bundle; and for the engine, a Python with `numpy` and `onnxruntime` and the Silero model it documents. A run takes about a minute. It opens no microphone and touches no running service.

**To compare two versions**, give both in one run: `--variant base=DIR --variant head=DIR`, each a checkout of this repository. They take turns under the same conditions and are compared sample by sample. Do not compare result files from different machines.

## The budget

`budget.json` holds, for each scenario, the most it may cost: time without recognition, connections opened after stop, and bytes sent in request bodies. `check` exits with 1 and names the scenario when a result goes over. A time may exceed its limit by 60 ms or 5%, whichever is more, because machines differ; the two counts have no margin. Only a run with the default samples and lanes can be checked, because they decide when recognition ends and how many dictations are the first after a start.

`speech-budget.json` does the same for speech: time to the first sound, silence between parts in the worst sample, and characters sent, which is what xAI charges for. The 60 ms apply to the silence too.

After an improvement, `gruve-bench tighten result.json --budget budget.json` lowers the limits. It never raises one. Raising a limit means editing the file, where a reviewer sees it.

Nothing runs this automatically yet.

## How it works

Each scenario gets its own network namespace with no route out. In it, the provider's real host name leads to a stand-in with a throwaway certificate, and loopback has the provider's round-trip time and a 40 Mbit/s limit. TCP and TLS therefore behave as they would over that distance, slow start included. The engine and its controller run unmodified. `pw-record` and the input method are replaced by programs that play a clip at speaking speed and report the text.

The start and stop go through `gruve toggle`, as the key binding does, so its start-up time counts.

| Stage | Meaning |
|---|---|
| recognising | the provider is working on the speech; nothing here can shorten it |
| connecting | TCP and TLS handshakes |
| uploading | the request with the audio |
| unnoticed | the text is ready and the engine has not asked |
| exchanging | other requests and their answers |
| stopping | key press until the microphone is closed |
| local | the rest: trimming silence, filters, handing over the text |

A moment that fits several stages counts for the first in the table, so the stages add up to the total. "Without recognition" is the total minus the first row.

## Speech

`speech` presses the key through `gruve speak toggle` and lets the real dispatcher and its worker speak a paragraph (375 characters) and a page (1757 characters) with an xAI voice. The stand-in for `mpv` notes the first sound, reads the rest as fast as it comes, and works out how long a listener would have heard nothing because a part was late. The stand-in for `gruve-voices` supplies the selected text. A sample fails unless the requests hold the whole text once and the player gets the sound of all of it, in order.

- xAI's stand-in answers after 0.65 s plus 1.7 ms per character and then sends everything at once. That was fitted to a few real requests on 2026-12-23. Real answers varied much more: the same text once took twice as long. Those requests are not in the results.
- The length of the sound is a guess, 15 characters per second. It decides whether a later part is in time. The sound travels at the 40 Mbit/s measured for uploads, which takes about 1.1 s for the page. Only a version that fetches everything first waits for that, so its times, and the gain over it, may be too high.
- The start-up time of the real `mpv` and the sound system after it, and the time the real `gruve-voices` takes to answer, are not included.
- The start-up of the dispatcher's own programs does count, so the limits belong to an idle machine with an i7-12700. With a load of about 8 on its 20 threads, the same code was 40 to 140 ms slower and mostly over budget; those runs were not kept. Elsewhere, compare two versions in one run.
- Speech from the local voices is not measured.
- Whether the joins between parts sound natural is for a person to judge.

## What the numbers rest on

- **Round trips** were measured once, on 2026-12-23, from one workstation: Soniox 134 ms, AssemblyAI 214 ms, OpenAI and xAI 11 ms to their edge. Three uploads to a public speed test on that connection ran at 32 to 74 Mbit/s.
- **Recognition times are guesses.** They cancel out of "without recognition", except that a poll sent during recognition is hidden by it. The 15 ms that Soniox and AssemblyAI take for each other request is also a guess, and it stays in the result.
- **Polling is sampled coarsely.** For the providers that are polled, recognition ends at twelve moments spread evenly over 2.4 s. One sample that just misses a poll moves the mean by a twelfth of the polling cycle, about 75 ms for Soniox and 150 ms for AssemblyAI today, and the interval does not show this. Judge a change to polling with `--samples 48`, which places the moments 50 ms apart in the same range. The result holds for recognition that takes, with the short clip, 1 to 3.4 s at Soniox and 1.7 to 4.1 s at AssemblyAI. A schedule that slows down over time can still be worse for long dictations, so calculate those separately.
- Looking up host names is not included. On that workstation it took 2 to 174 ms per connection.
- Connections are closed between samples, because people pause for longer than servers keep idle connections.
- The microphone stand-in stops at once. The time the real `pw-record` needs to stop is not included.
- A FLAC upload is not decoded. One that lost most of its sound is refused, but smaller damage is not noticed.
- The clips are synthetic speech from Kokoro with faint noise added. `short` is 4.3 s; `paused` is 16.7 s with a two-second pause that the engines trim.
- **Start to microphone** is reported but has no budget. The cold figure depends on how busy the machine is, and all lanes start their engines at once.
- The benchmark says nothing about accuracy.

**Noise**: the same code entered as both variants differed by 0 to 25 ms on average over twelve samples, with 95% intervals from ±3 to ±51 ms. A difference smaller than its own interval is inconclusive.

`results/2026-12-23-baseline.json` is the starting point: dictation at `71b962f`, before any speed-up and before it was part of this repository. Such an older checkout can still be a variant; for speech, name the dictation checkout that belongs to it with `--sign-in`. Print it with `gruve-bench show`.

`results/2026-12-23-speech.json` holds the dispatcher at `ecbb60a`, which fetches all of the sound before playing any, as `base`, and the one that #18 merged at `73c576d`, which starts with the first sentence, as `head`. The speech budget is set from `head`.
