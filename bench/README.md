# gruve-bench

Times dictation from the key press that stops recording until the text is handed over, and says where the time went. The cloud providers are local stand-ins, so a run is repeatable, costs nothing and needs no keys.

## Run it

```sh
cd bench
cargo build --release
./target/release/gruve-bench dictation --variant base=../engines/stt --silero silero-v6.2.onnx --out result.json
./target/release/gruve-bench check result.json --budget budget.json
```

It needs Linux with user namespaces, `unshare`, `ip`, `tc` with the netem scheduler, and `mount`; and for the engine, a Python with `numpy` and `onnxruntime` and the Silero model it documents. A run takes about a minute. It opens no microphone and touches no running service.

**To compare two versions**, give both in one run: `--variant base=DIR --variant head=DIR --lanes 6`. They take turns under the same conditions and are compared sample by sample. Do not compare result files from different machines.

## The budget

`budget.json` holds, for each scenario, the most it may cost: time without recognition, connections opened after stop, and bytes sent. `check` exits with 1 and names the scenario when a result goes over. A time may exceed its limit by 60 ms or 5%, whichever is more, because machines differ; the two counts do not depend on the machine and have no margin. Only a run with the default six samples can be checked, because the number of samples decides when recognition ends.

After an improvement, `gruve-bench tighten result.json --budget budget.json` lowers the limits. It never raises one. Raising a limit means editing the file, where a reviewer sees it.

Nothing runs this automatically yet.

## How it works

Each scenario gets its own network namespace with no route out. In it, the provider's real host name leads to a stand-in with a throwaway certificate, and loopback has the provider's round-trip time and a 40 Mbit/s limit. TCP and TLS therefore behave as they would over that distance, slow start included. The engine and its controller run unmodified. `pw-record` and the input method are replaced by programs that play a clip at speaking speed and report the text.

The start and stop go through `bnuuy-stt toggle`, as the key binding does, so its start-up time counts.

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

## What the numbers rest on

- **Round trips** were measured once, on 2026-12-23, from one workstation: Soniox 134 ms, AssemblyAI 214 ms, OpenAI and xAI 11 ms to their edge. Three uploads to a public speed test on that connection ran at 32 to 74 Mbit/s.
- **Recognition times are guesses**, spread over 2.4 s for the providers that are polled, so that no polling interval is favoured. An interval much longer than that could still be missed. They cancel out of "without recognition", except that a poll sent during recognition is hidden by it.
- Looking up host names is not included. On that workstation it took 2 to 174 ms per connection.
- Connections are closed between samples, because people pause for longer than servers keep idle connections.
- The clips are synthetic speech from Kokoro with faint noise added. `short` is 4.3 s; `paused` is 16.7 s with a two-second pause that the engines trim.
- **Start to microphone** is reported but has no budget. The cold figure depends on how busy the machine is, and all lanes start their engines at once.
- The benchmark says nothing about accuracy.

**Noise**: the same code entered as both variants differed by 0 to 34 ms on average over six samples, with 95% intervals from ±7 to ±93 ms. A difference smaller than its own interval is inconclusive.

`results/2026-12-23-baseline.json` is the starting point: bnuuy-stt at `71b962f`, before any speed-up. Print it with `gruve-bench show`.
