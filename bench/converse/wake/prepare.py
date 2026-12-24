"""Turns downloaded speech into one long recording per set, and says what is spoken where.

usage: prepare.py SPEECH OUT SET...

Writes parts of about an hour: OUT/<set>-<number>.s16 (16 kHz, one channel, no header) and
OUT/<set>-<number>.tsv with the first sample, the last sample, the speaker, the words of each clip
and what others said meanwhile. In a meeting everybody can be heard in every clip, but its
transcript has only one of them. The others are listed as "<first sample> <last sample> <words>",
with " / " in between. Clips follow each other with 0.8 s of faint noise in between, so that a
sentence begins after a pause, as it does in a room.
"""

import collections
import io
import itertools
import pathlib
import sys

import numpy
import pyarrow.parquet
import soundfile

RATE = 16_000
PAUSE = RATE * 8 // 10
# An hour of speech has something louder than this, also from far away.
QUIET = 1_000

# Which files make up a set, and which are for choosing thresholds.
SETS = {
    "choose-libri": ["libri-test-clean"],
    "choose-ami": ["ami-validation-0", "ami-validation-1"],
    "choose-people": ["people-validation-0"],
    "final-libri": ["libri-test-other"],
    "final-ami": ["ami-test-0", "ami-test-1", "ami-test-2"],
    "final-people": ["people-test-0"],
    "final-voxpopuli": ["voxpopuli-test"],
}
TEXT_COLUMNS = ["raw_text", "text"]
SPEAKER_COLUMNS = ["speaker_id", "meeting_id"]
# With these, a clip has a place in a meeting, and other clips can lie at the same moment.
MOMENT_COLUMNS = ["meeting_id", "begin_time", "end_time"]


def find_column(row, names):
    return next((row[name] for name in names if row.get(name) not in (None, "")), "")


def tidy(text):
    return " ".join(str(text).split())


def read_moments(paths):
    """Says for each meeting when which words were said."""
    moments = collections.defaultdict(list)
    for path in paths:
        file = pyarrow.parquet.ParquetFile(path)
        if not set(MOMENT_COLUMNS) <= set(file.schema_arrow.names):
            continue
        for row in file.read(columns=[*MOMENT_COLUMNS, "text"]).to_pylist():
            moments[row["meeting_id"]].append((row["begin_time"], row["end_time"], tidy(row["text"])))
    return moments


def said_meanwhile(row, moments):
    """What others said during the clip, with the samples counted from its beginning."""
    if row.get("meeting_id") not in moments:
        return []
    own = (row["begin_time"], row["end_time"], tidy(row["text"]))
    others = [
        moment
        for moment in moments[row["meeting_id"]]
        if moment != own and moment[0] < own[1] and own[0] < moment[1]
    ]
    return [
        (round((begin - own[0]) * RATE), round((end - own[0]) * RATE), text)
        for begin, end, text in sorted(others)
    ]


def read_clips(path, moments):
    file = pyarrow.parquet.ParquetFile(path)
    for batch in file.iter_batches(batch_size=64):
        for row in batch.to_pylist():
            # Some files hold fractions. Read as whole numbers they would be next to silent.
            samples, rate = soundfile.read(io.BytesIO(row["audio"]["bytes"]))
            assert rate == RATE and samples.ndim == 1, (path, rate, samples.shape)
            text = tidy(find_column(row, TEXT_COLUMNS))
            samples = numpy.round(samples * 32768).clip(-32768, 32767).astype("<i2")
            yield samples, find_column(row, SPEAKER_COLUMNS), text, said_meanwhile(row, moments)


def write_part(name, clips, out):
    """Takes clips until the part is an hour long. Returns the seconds of the clips."""
    noise = numpy.random.default_rng(1)
    position = 0
    spoken = 0
    loudest = 0
    finished = [out / f"{name}.s16", out / f"{name}.tsv"]
    unfinished = [path.with_name(path.name + ".part") for path in finished]

    with open(unfinished[0], "wb") as audio, open(unfinished[1], "w") as table:
        for samples, speaker, text, meanwhile in clips:
            pause = numpy.round(noise.normal(0, 4, PAUSE)).astype("<i2")
            audio.write(pause.tobytes())
            audio.write(samples.tobytes())
            begin = position + PAUSE
            position = begin + len(samples)
            spoken += len(samples)
            loudest = max(loudest, int(abs(samples.astype(int)).max(initial=0)))
            others = " / ".join(
                f"{max(begin, begin + first)} {min(position, begin + last)} {words}"
                for first, last, words in meanwhile
            )
            print(begin, position, speaker, text, others, sep="\t", file=table)
            if position > 3600 * RATE:
                break
    if loudest <= QUIET:
        sys.exit(f"{name} is next to silent, its loudest sample is {loudest}")
    for path, final_path in zip(unfinished, finished):
        path.replace(final_path)
    return spoken / RATE


def write_set(name, speech, out):
    paths = [speech / f"{source}.parquet" for source in SETS[name]]
    moments = read_moments(paths)
    clips = (clip for path in paths for clip in read_clips(path, moments))
    for number in itertools.count(1):
        first = next(clips, None)
        if first is None:
            break
        part = f"{name}-{number}"
        seconds = write_part(part, itertools.chain([first], clips), out)
        print(f"{part}: {seconds / 3600:.2f} hours of clips")


speech, out = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
out.mkdir(parents=True, exist_ok=True)
for name in sys.argv[3:]:
    write_set(name, speech, out)
