#!/usr/bin/env python3
"""Acceptance check for eva-ears. It judges the built binary only by what it prints:

    eva-ears --source file:PATH --format jsonl
    -> one JSON object per finalized segment on stdout: {"text","start_ms","end_ms","label"}
    -> everything else on stderr.

Clips come from three places (see fixtures/README.md):
    included   fixtures/, public-domain speech
    generated  made with espeak-ng for each run; skipped when it is not installed
    local      your own recordings in $EVA_FIXTURES_DIR; skipped when it is not set

Models dir: $EVA_MODELS_DIR (default: models/ beside this file).

Usage:
    ./verify.sh                 # auto-find the binary
    ./verify.sh path/to/eva-ears
Exit 0 = nothing failed. 1 = a failure. 2 = the binary or the models are missing.
"""
import array, glob, json, math, os, random, re, shutil, subprocess, sys, tempfile, wave
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.abspath(__file__))
MODELS = os.environ.get("EVA_MODELS_DIR", os.path.join(HERE, "models"))
RATE = 16_000
JOBS = 3  # clips at a time; each one loads the models and uses about two cores
WER_THRESHOLD = 0.30  # tolerance for phrasing ("gonna" for "going to") and repetition.
                      # Real defects (hallucinated filler, dropped words) are well past this.

def find_binary():
    if len(sys.argv) > 1:
        return sys.argv[1]
    for c in ("target/release/eva-ears", "target/debug/eva-ears", "eva-ears", "./eva-ears"):
        if os.path.isfile(c) and os.access(c, os.X_OK):
            return os.path.abspath(c)
    return None

def normalize(t):
    return re.sub(r"\s+", " ", re.sub(r"[^\w\s]", "", t.lower())).strip()

def wer(ref, hyp):
    r, h = normalize(ref).split(), normalize(hyp).split()
    if not r: return 0.0 if not h else 1.0
    # word-level Levenshtein
    d = list(range(len(h) + 1))
    for i in range(1, len(r) + 1):
        prev, d[0] = d[0], i
        for j in range(1, len(h) + 1):
            cur = d[j]
            d[j] = min(d[j] + 1, d[j-1] + 1, prev + (r[i-1] != h[j-1]))
            prev = cur
    return d[len(h)] / len(r)

def wer_rep(ref, hyp):
    """Repetition-tolerant WER: a recorded clip may say its sentence K times while the
    .txt has it once. Compare against the reference repeated round(len(hyp)/len(ref)) times."""
    rw, hw = normalize(ref).split(), normalize(hyp).split()
    if not rw:
        return 0.0 if not hw else 1.0
    k = max(1, round(len(hw) / len(rw)))
    return wer(" ".join(rw * k), hyp)

def run(binary, wav):
    env = dict(os.environ, EVA_MODELS_DIR=MODELS)
    p = subprocess.run([binary, "--source", f"file:{wav}", "--format", "jsonl"],
                       capture_output=True, text=True, env=env, timeout=300)
    if p.returncode:
        return None, f"exit status {p.returncode}: {p.stderr.strip()[-300:]}"
    segs = []
    for line in p.stdout.splitlines():
        line = line.strip()
        if not line: continue
        try: segs.append(json.loads(line))
        except json.JSONDecodeError:
            return None, f"non-JSON on stdout (stdout must be transcripts only): {line[:80]!r}"
    return segs, None

def speech_text(segs):
    return " ".join(s.get("text","") for s in segs
                    if s.get("label","speech") == "speech" and s.get("text","").strip())

def speech_count(segs):
    return sum(1 for s in segs
              if s.get("label","speech") == "speech" and s.get("text","").strip())

results = []  # (name, status, detail)   status in PASS/FAIL/SKIP
def record(n, ok, detail=""): results.append((n, "PASS" if ok else "FAIL", detail))
def skip(n, detail): results.append((n, "SKIP", detail))

# --- generated clips ---------------------------------------------------------

def say(espeak, text, folder):
    """Speech as 16 kHz samples. espeak-ng writes 22.05 kHz mono."""
    path = os.path.join(folder, "espeak.wav")
    subprocess.run([espeak, "-v", "en-us", "-s", "150", "-w", path, text], check=True)
    with wave.open(path) as w:
        source, rate = array.array("h", w.readframes(w.getnframes())), w.getframerate()
    os.remove(path)
    out = array.array("h")
    for i in range(len(source) * RATE // rate):
        at = i * rate / RATE
        left = int(at)
        right = min(left + 1, len(source) - 1)
        out.append(round(source[left] + (source[right] - source[left]) * (at - left)))
    return out

def silence(seconds):
    return array.array("h", bytes(2 * int(RATE * seconds)))

def noise(seconds, level):
    source = random.Random(1)
    return array.array("h", (round(source.gauss(0, level)) for _ in range(int(RATE * seconds))))

def melody(seconds):
    notes = [262, 330, 392, 523, 392, 330]
    out = array.array("h")
    for i in range(int(RATE * seconds)):
        t = i / RATE
        fade = math.exp(-4 * (t % 0.5))
        out.append(round(8000 * fade * math.sin(2 * math.pi * notes[int(t * 2) % len(notes)] * t)))
    return out

def save(root, name, samples, text=None):
    path = os.path.join(root, name)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    padded = silence(0.5) + samples + silence(1.5)
    with wave.open(path + ".wav", "wb") as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(RATE)
        w.writeframes(padded.tobytes())
    if text:
        with open(path + ".txt", "w") as f: f.write(text)

def generate_sounds(root):
    save(root, "negative/silence", silence(8))
    save(root, "negative/noise", noise(8, 1500))
    save(root, "negative/melody", melody(8))

def generate_speech(root, espeak):
    for name, text in {
        "fox": "The quick brown fox jumps over the lazy dog.",
        "library": "The library opens every morning and closes late in the evening.",
    }.items():
        save(root, f"known/{name}", say(espeak, text, root), text)

    text = "Please put the blue book back on the shelf before you leave the room."
    speech = say(espeak, text, root)
    fade = len(speech) // 2
    quiet = array.array("h", (round(s * (1 - 0.8 * max(0, i - fade) / fade)) for i, s in enumerate(speech)))
    save(root, "hard/trailing-off", quiet, text)

    text = "The train to the coast leaves from the old station this evening."
    speech = say(espeak, text, root)
    hiss = noise(len(speech) / RATE + 1, 300)
    save(root, "hard/over-noise", array.array("h", (max(-32768, min(32767, s + h)) for s, h in zip(speech, hiss))), text)

    save(root, "hard/start-stop", say(espeak, "This is the first sentence.", root) + silence(3)
         + say(espeak, "And here comes the second sentence.", root))

# --- checks ------------------------------------------------------------------

def check(binary, folder, origin):
    clips = glob.glob(f"{folder}/*/*.wav")
    with ThreadPoolExecutor(JOBS) as pool:
        heard = dict(zip(clips, pool.map(lambda clip: run(binary, clip), clips)))

    # known/*.wav -> transcript ~ sibling .txt
    for wav in sorted(glob.glob(f"{folder}/known/*.wav")):
        txt = wav[:-4] + ".txt"
        name = f"{origin}/known/{os.path.basename(wav)}"
        if not os.path.isfile(txt):
            skip(name, "no expected .txt"); continue
        segs, err = heard[wav]
        if err: record(name, False, err); continue
        exp = open(txt).read().strip()
        e = wer_rep(exp, speech_text(segs))
        record(name, e <= WER_THRESHOLD, f"WER={e:.2f} got={speech_text(segs)!r}")

    # negative/*.wav -> ZERO transcribed speech segments
    for wav in sorted(glob.glob(f"{folder}/negative/*.wav")):
        name = f"{origin}/negative/{os.path.basename(wav)}"
        segs, err = heard[wav]
        if err: record(name, False, err); continue
        n = speech_count(segs)
        record(name, n == 0, f"{n} speech segment(s) (must be 0)")

    # hard cases
    for wav, kind in [("trailing-off", "tail"), ("start-stop", "count"), ("over-noise", "tail")]:
        path = f"{folder}/hard/{wav}.wav"
        name = f"{origin}/hard/{wav}.wav"
        if not os.path.isfile(path): continue
        segs, err = heard[path]
        if err: record(name, False, err); continue
        if kind == "count":
            c = speech_count(segs)
            record(name, c >= 2, f"{c} segments across pauses (expect >=2)")
        else:
            txt = path[:-4] + ".txt"
            if not os.path.isfile(txt): skip(name, "no expected .txt"); continue
            exp = open(txt).read().strip()
            got = speech_text(segs)
            # tail test: the LAST few expected words must survive (no clipping)
            tail = " ".join(normalize(exp).split()[-4:])
            record(name, tail and tail in normalize(got), f"tail={tail!r} got={got!r}")

def main():
    binary = find_binary()
    if not binary:
        print("binary not built yet (no eva-ears found). Build it, then re-run.", file=sys.stderr)
        sys.exit(2)
    if not os.path.isdir(MODELS):
        print(f"no models at {MODELS}. Set EVA_MODELS_DIR, then re-run.", file=sys.stderr)
        sys.exit(2)
    print(f"binary : {binary}")
    print(f"models : {MODELS}\n")

    check(binary, os.path.join(HERE, "fixtures"), "included")
    with tempfile.TemporaryDirectory(prefix="eva-ears-verify-") as folder:
        generate_sounds(folder)
        espeak = shutil.which("espeak-ng")
        if espeak: generate_speech(folder, espeak)
        else: skip("generated speech", "espeak-ng is not installed")
        check(binary, folder, "generated")
    local = os.environ.get("EVA_FIXTURES_DIR")
    if not local: skip("local recordings", "EVA_FIXTURES_DIR is not set")
    elif not glob.glob(f"{local}/*/*.wav"): record("local recordings", False, f"no clips in {local}/*/")
    else: check(binary, local, "local")

    # report
    print(f"{'CLIP':<34} RESULT  DETAIL")
    print("-" * 78)
    for n, s, d in results:
        c = {"PASS":"\033[32m","FAIL":"\033[31m","SKIP":"\033[33m"}[s]
        print(f"{n:<34} {c}{s}\033[0m    {d}")
    p = sum(1 for _,s,_ in results if s=="PASS")
    f = sum(1 for _,s,_ in results if s=="FAIL")
    k = sum(1 for _,s,_ in results if s=="SKIP")
    print("-" * 78)
    print(f"{p} pass, {f} fail, {k} skip")
    sys.exit(1 if f else 0)

if __name__ == "__main__":
    main()
