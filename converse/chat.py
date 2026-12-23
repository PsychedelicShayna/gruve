"""Talk with a model at xAI: what you say is sent to it, and its answer is spoken."""
from __future__ import annotations

import argparse
import re
import subprocess
import sys
import uuid

from ..core.paths import listener_socket
from ..core.process import installed
from ..hear.phrases import receive
from ..shape.styles.xai import respond, rewrite

SUBMIT_PHRASES: tuple[str, ...] = (
    "carriage return",
    "press enter",
    "hit enter",
    "submit",
    "send",
    "enter",
    "return",
)

CHAT_INSTRUCTIONS = """\
You are in a voice conversation with the user.
Respond naturally and conversationally.
Keep answers concise unless they ask for depth.
Do not mention transcription unless it is necessary to clarify what you heard.
"""

INTENT_INSTRUCTIONS = """\
You are a voice intent filter.

Input is live STT text that may contain disfluencies, partial corrections, or
spoken punctuation. Rewrite it into the message the user most likely intended
to send.

Preserve their meaning, tone, and technical terms. Do not answer the message.
Return only the rewritten user message. No commentary.
"""


def eprint(text: str) -> None:
    print(text, file=sys.stderr, flush=True)


def comparable_text(text: str) -> str:
    return re.sub(r"[^\w\s-]", "", text.lower()).strip()


def split_submit(text: str) -> tuple[str, bool]:
    stripped = text.strip()
    comparable = comparable_text(stripped)
    for phrase in SUBMIT_PHRASES:
        if comparable == phrase:
            return "", True
        if comparable.endswith(" " + phrase):
            keep_words = len(comparable[: -len(phrase)].rstrip().split())
            original_words = stripped.split()
            return " ".join(original_words[:keep_words]).strip(), True
    return stripped, False


def speak(text: str) -> None:
    """Queue it for the local voice that is loaded."""
    subprocess.run([installed("gruve-voices", "bnuuy-tts"), "say"], input=text, text=True, check=True, timeout=60,
                   stdout=subprocess.DEVNULL)


class Chat:
    def __init__(self, ns: argparse.Namespace) -> None:
        self.ns = ns
        self.cache_key = str(uuid.uuid4())
        self.previous = ""  # xAI keeps the conversation; this is its last answer's id.
        self.buffer: list[str] = []

    def ask(self, text: str) -> str:
        body = {"model": self.ns.model, "input": [{"role": "user", "content": text}], "store": True,
                "prompt_cache_key": self.cache_key}
        if self.previous:
            body["previous_response_id"] = self.previous
        else:
            body["instructions"] = self.ns.instructions
        answer, response_id = respond(body, self.ns.timeout)
        self.previous = response_id or self.previous
        return answer

    def submit(self, text: str) -> None:
        if self.ns.intent_first:
            text = rewrite(text, model=self.ns.intent_model, instructions=INTENT_INSTRUCTIONS,
                           cache_key=f"{self.cache_key}-intent", timeout=self.ns.timeout)
        eprint(f"you> {text}")
        answer = self.ask(text)
        if not answer:
            eprint("the answer is empty")
            return
        print(answer, flush=True)
        if not self.ns.silent:
            speak(answer)

    def handle(self, text: str) -> None:
        if self.ns.submit_mode == "immediate":
            self.submit(text)
            return
        prefix, submit = split_submit(text)
        if prefix:
            self.buffer.append(prefix)
            eprint(f"so far: {' '.join(self.buffer)}")
        if submit:
            text = " ".join(self.buffer)
            self.buffer.clear()
            if text:
                self.submit(text)


def parse_args(arguments: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--socket", default=listener_socket())
    parser.add_argument("--model", default="grok-4.3")
    parser.add_argument("--instructions", default=CHAT_INSTRUCTIONS)
    parser.add_argument("--timeout", type=float, default=180)
    parser.add_argument("--submit-mode", choices=("keyword", "immediate"), default="keyword",
                        help='keyword collects phrases until one ends with "enter", "submit" or "send"')
    parser.add_argument("--intent-first", action="store_true", help="first have a model work out what was meant")
    parser.add_argument("--intent-model", default="grok-4.20-0309-non-reasoning")
    parser.add_argument("--silent", action="store_true", help="only print the answers")
    parser.add_argument("--forever", action="store_true")
    return parser.parse_args(arguments)


def main() -> int:
    ns = parse_args()
    chat = Chat(ns)
    for text in receive(ns.socket, ns.forever):
        try:
            chat.handle(text)
        except Exception as exc:
            eprint(f"chat: {exc}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
