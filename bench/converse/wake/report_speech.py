"""Counts false wakes in public speech.

usage: report_speech.py SETS HITS [SET-PREFIX] [--show]

SETS is the folder that `prepare.py` wrote, HITS the folder with what was noticed in each part.

A phrase counts as said if somebody's transcript has it, and it was noticed between the first
sample of that sentence and a second after its last. Each time that it is in a transcript excuses
one hit. So a phrase that was said twice and written down once counts as one false wake: rather too
many than too few. `--show` prints the hits that count as false, with the transcript around them.
"""

import collections
import pathlib
import re
import sys

RATE = 16_000
# 95% of the calls are noticed within half a second of their end.
LATE = RATE
# As `words.rs` in `hear/wake` finds them. `phrases.tsv` there tests both.
WORD = re.compile(r"""
    \#
    | (?: (?<![^\W_]) [.-] (?=\d) )?  # "-1" and ".5", but not in "number-1"
      (?: \d [.,] (?=\d) | [+−] (?=\d) | [^\W_] | ' )+
""", re.VERBOSE)
SPELLINGS = {
    "Computer": [["computer"]],
    "NumberOne": [["number", "one"], ["number", "1"], ["no", "1"], ["#", "1"], ["number", "ones"]],
}


def split_into_words(text):
    words = [word.strip("'") for word in WORD.findall(text.lower().replace("’", "'"))]
    return [word for word in words if word]


def count_phrase(text, phrase):
    words = split_into_words(text)
    return sum(words[at : at + len(spelling)] == spelling
               for at in range(len(words)) for spelling in SPELLINGS[phrase])


def read_rows(path):
    return [line.rstrip("\n").split("\t") for line in open(path) if not line.startswith("#")]


def list_sentences(clips):
    """All that was written down, as (first sample, last sample, words)."""
    for begin, end, _, text, others in clips:
        yield int(begin), int(end), text
        for other in filter(None, others.split(" / ")):
            first, last, words = other.split(" ", 2)
            yield int(first), int(last), words


def excuse_hits(hits, sentences, phrase):
    """Gives each time the phrase was written down to the first hit that fits. Returns the rest."""
    left = sorted(hits)
    # Whatever ends first has the fewest hits to choose from. Then as many as possible fit.
    for begin, end, words in sorted(sentences, key=lambda sentence: sentence[1]):
        for _ in range(count_phrase(words, phrase)):
            fitting = next((hit for hit in left if begin <= hit <= end + LATE), None)
            if fitting is not None:
                left.remove(fitting)
    return left


def count_part(clips_path, hits_path, show):
    clips = read_rows(clips_path)
    sentences = list(list_sentences(clips))
    hits = read_rows(hits_path)
    counts = collections.Counter()
    counts["seconds"] = sum(int(clip[1]) - int(clip[0]) for clip in clips) / RATE
    for phrase in SPELLINGS:
        noticed = [int(hit[1]) for hit in hits if hit[0] == phrase]
        false = excuse_hits(noticed, sentences, phrase)
        # Only what each clip's own speaker says. What others say meanwhile is in several clips.
        counts[phrase, "in transcript"] = sum(count_phrase(clip[3], phrase) for clip in clips)
        counts[phrase, "said"] = len(noticed) - len(false)
        counts[phrase, "not said"] = len(false)
        for hit in false if show else []:
            around = [words for begin, end, words in sentences if begin <= hit <= end + LATE]
            print("#", hits_path.stem, phrase, f"{hit / RATE:.1f} s", " / ".join(around), sep="\t")
    return counts


def report(sets_folder, hits_folder, prefix, show):
    totals = collections.defaultdict(collections.Counter)
    for hits_path in sorted(hits_folder.glob(f"{prefix}*.tsv")):
        name = hits_path.stem.rsplit("-", 1)[0]
        counts = count_part(sets_folder / hits_path.name, hits_path, show)
        totals[name] += counts
        totals["all"] += counts

    print("set\thours\tphrase\tmentions in the clips\tnoticed, said\tnoticed, not said\tnot said, per 8 h")
    for name, counts in totals.items():
        hours = counts["seconds"] / 3600
        rows = [(phrase, [counts[phrase, kind] for kind in ("in transcript", "said", "not said")]) for phrase in SPELLINGS]
        rows.append(("both", [sum(column) for column in zip(*(row for _, row in rows))]))
        for phrase, row in rows:
            print(name, f"{hours:.1f}", phrase, *row, f"{row[2] / hours * 8:.2f}", sep="\t")


if __name__ == "__main__":
    arguments = [argument for argument in sys.argv[1:] if argument != "--show"]
    sets_folder, hits_folder, prefix = (*arguments, "")[:3]
    report(pathlib.Path(sets_folder), pathlib.Path(hits_folder), prefix, "--show" in sys.argv)
