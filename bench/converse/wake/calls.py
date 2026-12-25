"""Lists the calls that text-to-speech voices will speak, and turns their words into sounds.

usage: calls.py OUT

Writes OUT/<part>/<voice>.list for `gruve-wake-bench say` and OUT/<part>/calls.tsv with the name,
the phrase, the place of the phrase and the words of each call. The part `choose` is for choosing
thresholds and `final` for the final numbers. They share neither a speaker nor a sentence.
"""

import pathlib
import random
import subprocess
import sys

# The sentences are invented. "{}" is the wake phrase.
SENTENCES = {
    "choose": {
        "alone": ["{}."],
        "start": ["{}, what is the weather like tomorrow?", "{}, open the second tab.",
                  "{}, how long is the river?", "{}, please turn the page."],
        "lead-in": ["Hey {}.", "Okay {}, show me the map.", "Right, {}, go on.", "Yes, {}."],
        "end": ["Stop, {}.", "Why is that, {}?", "Go back one page, {}."],
        "middle": ["I think that is enough, {}, close the window."],
    },
    "final": {
        "alone": ["{}."],
        "start": ["{}, find a recipe for lentil soup.", "{}, is the shop still open?",
                  "{}, read me the last line.", "{}, make the picture bigger."],
        "lead-in": ["Hey {}, wait a moment.", "Alright {}.", "Well, {}, try the other one.",
                    "So, {}, what now?"],
        "end": ["Try again, {}.", "What does it cost, {}?", "Thank you, {}."],
        "middle": ["That looks good to me, {}, save it."],
    },
}
PHRASES = {"Computer": "computer", "NumberOne": "number one"}

# Voice, kind, accents (espeak's names) and the speakers to draw from. The speakers of VCTK come
# from England, Scotland, Ireland, Wales, India, North America, Australia, New Zealand and
# South Africa. The last speakers of Kokoro are native in other languages.
VOICES = [
    ("vctk", "piper", ["en-gb", "en-gb-scotland", "en-gb-x-rp"], range(109)),
    ("libritts", "piper", ["en-us"], range(904)),
    ("kokoro-us", "kokoro", ["en-us"], range(20)),
    ("kokoro-gb", "kokoro", ["en-gb"], range(20, 28)),
    ("kokoro-abroad", "kokoro", ["en-us", "en-gb"], range(28, 53)),
]
SPEAKERS_PER_PART = {"vctk": 40, "libritts": 40, "kokoro-us": 10, "kokoro-gb": 4, "kokoro-abroad": 12}
SPEEDS = [0.8, 1.0, 1.0, 1.2, 1.4]


def find_sounds(texts, accent):
    """The sounds of each text, one line each."""
    lines = []
    for text in texts:
        spoken = subprocess.run(
            ["espeak-ng", "-q", "--ipa", "-v", accent, text],
            capture_output=True, text=True, check=True,
        ).stdout
        # espeak drops punctuation. The commas make the voice pause, as a person does.
        lines.append(", ".join(line.strip() for line in spoken.splitlines() if line.strip()) + ".")
    return lines


def list_calls(part, voice, kind, accents, speakers, chance):
    """One line for `say` and one row for the table per call."""
    kinds = list(SENTENCES[part])
    for index, speaker in enumerate(speakers):
        # Each speaker says both phrases alone and in two other places.
        places = ["alone"] + chance.sample(kinds[1:], 2)
        for phrase, words in PHRASES.items():
            for place in places:
                text = chance.choice(SENTENCES[part][place]).format(words)
                accent = accents[index % len(accents)]
                yield {
                    "name": f"{voice}-{speaker}-{phrase}-{place}", "voice": voice, "kind": kind,
                    "speaker": speaker, "speed": chance.choice(SPEEDS), "accent": accent,
                    "phrase": phrase, "place": place, "text": text,
                }


def main():
    out = pathlib.Path(sys.argv[1])
    chance = random.Random(1)
    drawn = {}
    for voice, _, _, speakers in VOICES:
        count = SPEAKERS_PER_PART[voice]
        both = chance.sample(list(speakers), 2 * count)
        drawn[voice] = {"choose": both[:count], "final": both[count:]}

    for part in SENTENCES:
        folder = out / part
        folder.mkdir(parents=True, exist_ok=True)
        with open(folder / "calls.tsv", "w") as table:
            for voice, kind, accents, _ in VOICES:
                calls = list(list_calls(part, voice, kind, accents, drawn[voice][part], chance))
                sounds = {}
                for accent in accents:
                    texts = sorted({call["text"] for call in calls if call["accent"] == accent})
                    for text, sound in zip(texts, find_sounds(texts, accent)):
                        # Kokoro writes the American "er" with two signs.
                        sounds[accent, text] = (
                            sound.replace("ɚ", "əɹ") if kind == "kokoro" else sound
                        )
                with open(folder / f"{voice}.list", "w") as speak:
                    for call in calls:
                        sound = sounds[call["accent"], call["text"]]
                        print(call["name"], call["speaker"], call["speed"], sound,
                              sep="\t", file=speak)
                        print(call["name"], call["phrase"], call["place"], call["voice"],
                              call["accent"], call["speed"], call["text"], sep="\t", file=table)


if __name__ == "__main__":
    main()
