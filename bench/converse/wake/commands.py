"""Lists sentences that are no calls, and spoken commands with the same words inside sentences, to
learn whether the spotter could hear "stop" and "over" as well.

usage: commands.py OUT

Writes OUT/<part>/<voice>.list and OUT/<part>/calls.tsv for the parts `commands` and `harmless`,
as `calls.py` does. The sentences of GRUVE itself are spoken by one voice and go to
OUT/own-speech/.
"""

import pathlib
import random
import sys

from calls import SPEEDS, VOICES, find_sounds

# The words are invented. The name of a group tells what should be heard in it.
GROUPS = {
    "commands": {
        "stop alone": ["Stop."],
        "computer, stop": ["Computer, stop."],
        "number one, stop": ["Number one, stop."],
        "stop, number one": ["Stop, number one."],
        "stop in a sentence": ["The bus stop is around the corner.", "I can't stop laughing.",
                               "We could stop for lunch there.", "It rained without a stop."],
        "over at the end": ["Turn to page nine and take a picture, over.",
                            "Tell me how high the tower is, over."],
        "over in a sentence": ["Hand it over to the next person.", "The lesson is over now.",
                               "Come over for dinner."],
    },
    "harmless": {
        "the number one reason": ["The number one reason is the price."],
        "my computer is slow": ["My computer is slow."],
        "hand it over to": ["Hand it over to the next person."],
        "similar words": ["The commuter train is late again.", "They computed the total twice.",
                          "Number nine is next.", "There is a number on every door.",
                          "The cucumber won a prize.", "Put the pewter plate on the table.",
                          "A number of us want to go home.", "The competitor left early."],
    },
}
SPEAKERS = {"vctk": 24, "libritts": 24, "kokoro-us": 8, "kokoro-gb": 4, "kokoro-abroad": 8}
OWN_SPEECH = [
    "The first train leaves at nine and arrives a little before noon.",
    "I looked at three shops. The one by the harbour has the largest choice.",
    "The document has twelve pages, and the picture you want is on page four.",
    "It will be cloudy in the morning and clear up later in the day.",
    "The recipe needs two onions, a carrot, and half a litre of water.",
    "Your list has six items. The last one is a new light for the bicycle.",
]


def write_part(out, part, chance):
    folder = out / part
    folder.mkdir(parents=True, exist_ok=True)
    groups = GROUPS[part]
    with open(folder / "calls.tsv", "w") as table:
        for voice, _, accents, speakers in VOICES:
            with open(folder / f"{voice}.list", "w") as speak:
                for index, speaker in enumerate(chance.sample(list(speakers), SPEAKERS[voice])):
                    accent = accents[index % len(accents)]
                    texts = [chance.choice(texts) for texts in groups.values()]
                    for group, text, sound in zip(groups, texts, find_sounds(texts, accent)):
                        name = f"{voice}-{speaker}-{group.replace(' ', '-').replace(',', '')}"
                        speed = chance.choice(SPEEDS)
                        if voice.startswith("kokoro"):
                            sound = sound.replace("ɚ", "əɹ")
                        print(name, speaker, speed, sound, sep="\t", file=speak)
                        print(name, "-", group, voice, accent, speed, text, sep="\t", file=table)


def main():
    out = pathlib.Path(sys.argv[1])
    for number, part in enumerate(GROUPS):
        write_part(out, part, random.Random(2 + number))

    (out / "own-speech").mkdir(exist_ok=True)
    with open(out / "own-speech" / "kokoro.list", "w") as speak:
        for number, sound in enumerate(find_sounds(OWN_SPEECH, "en-us")):
            print(f"own-{number}", 3, 1.0, sound.replace("ɚ", "əɹ"), sep="\t", file=speak)


if __name__ == "__main__":
    main()
