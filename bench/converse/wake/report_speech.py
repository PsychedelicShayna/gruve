"""Counts false wakes in public speech.

usage: report_speech.py SETS HITS [SET-PREFIX]

SETS is the folder that `prepare.py` wrote, HITS the folder with what was noticed in each part.
A phrase counts as said if it is in the transcript that comes with the recording, or in that of
a clip beside it: in meetings, people talk at the same time and each has a clip of their own.
"""

import bisect
import collections
import pathlib
import re
import sys

RATE = 16_000
# The model needs a moment after the phrase, so a hit can lie behind the end of its clip.
LATE = RATE * 3 // 2
WORDS = {
    "Computer": re.compile(r"\bcomputer\b", re.I),
    "NumberOne": re.compile(r"\bnumber[ -](one|1)\b|\bno\.? ?1\b", re.I),
}


def read_rows(path):
    return [line.rstrip("\n").split("\t") for line in open(path) if not line.startswith("#")]


def was_said(clips, begins, phrase, noticed_at):
    here = bisect.bisect_left(begins, noticed_at) - 1
    return any(WORDS[phrase].search(clip[3]) for clip in clips[max(0, here - 2) : here + 3])


def count_part(clips_path, hits_path):
    clips = read_rows(clips_path)
    begins = [int(clip[0]) for clip in clips]
    counts = collections.Counter()
    counts["seconds"] = sum(int(clip[1]) - int(clip[0]) for clip in clips) / RATE
    for phrase in WORDS:
        counts[phrase, "in transcript"] = sum(len(WORDS[phrase].findall(clip[3])) for clip in clips)
    for phrase, noticed_at, *_ in read_rows(hits_path):
        said = was_said(clips, begins, phrase, int(noticed_at))
        counts[phrase, "said" if said else "not said"] += 1
    return counts


def report(sets_folder, hits_folder, prefix):
    totals = collections.defaultdict(collections.Counter)
    for hits_path in sorted(hits_folder.glob(f"{prefix}*.tsv")):
        name = hits_path.stem.rsplit("-", 1)[0]
        counts = count_part(sets_folder / hits_path.name, hits_path)
        totals[name] += counts
        totals["all"] += counts

    print("set\thours\tphrase\tin transcripts\tnoticed, said\tnoticed, not said\tnot said, per 8 h")
    for name, counts in totals.items():
        hours = counts["seconds"] / 3600
        for phrase in WORDS:
            wrong = counts[phrase, "not said"]
            print(name, f"{hours:.1f}", phrase, counts[phrase, "in transcript"],
                  counts[phrase, "said"], wrong, f"{wrong / hours * 8:.2f}", sep="\t")


if __name__ == "__main__":
    report(pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2]), sys.argv[3] if len(sys.argv) > 3 else "")
