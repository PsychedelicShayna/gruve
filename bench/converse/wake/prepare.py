"""Turns downloaded speech into one long recording per set, and says what is spoken where.

usage: prepare.py SPEECH OUT SET...

Writes parts of about an hour: OUT/<set>-<number>.s16 (16 kHz, one channel, no header) and
OUT/<set>-<number>.tsv with the first sample, the last sample, the speaker and the words of each
clip. Clips follow each other with 0.8 s of
faint noise in between, so that a sentence begins after a pause, as it does in a room.
"""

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


def find_column(row, names):
    return next((row[name] for name in names if row.get(name) not in (None, "")), "")


def read_clips(path):
    file = pyarrow.parquet.ParquetFile(path)
    for batch in file.iter_batches(batch_size=64):
        for row in batch.to_pylist():
            # Some files hold fractions. Read as whole numbers they would be next to silent.
            samples, rate = soundfile.read(io.BytesIO(row["audio"]["bytes"]))
            assert rate == RATE and samples.ndim == 1, (path, rate, samples.shape)
            text = " ".join(str(find_column(row, TEXT_COLUMNS)).split())
            samples = numpy.round(samples * 32768).clip(-32768, 32767).astype("<i2")
            yield samples, find_column(row, SPEAKER_COLUMNS), text


def write_part(name, clips, out):
    """Takes clips until the part is an hour long. Returns the seconds of the clips."""
    noise = numpy.random.default_rng(1)
    position = 0
    spoken = 0
    loudest = 0

    with open(out / f"{name}.s16", "wb") as audio, open(out / f"{name}.tsv", "w") as table:
        for samples, speaker, text in clips:
            pause = numpy.round(noise.normal(0, 4, PAUSE)).astype("<i2")
            audio.write(pause.tobytes())
            audio.write(samples.tobytes())
            begin = position + PAUSE
            position = begin + len(samples)
            spoken += len(samples)
            loudest = max(loudest, int(abs(samples.astype(int)).max(initial=0)))
            print(begin, position, speaker, text, sep="\t", file=table)
            if position > 3600 * RATE:
                break
    assert loudest > QUIET, f"{name} is next to silent, its loudest sample is {loudest}"
    return spoken / RATE


def write_set(name, speech, out):
    clips = (clip for source in SETS[name] for clip in read_clips(speech / f"{source}.parquet"))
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
