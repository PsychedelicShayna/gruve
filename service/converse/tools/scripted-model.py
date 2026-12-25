#!/usr/bin/env python3
"""A model provider that follows a script, for trying the real NeoPi without a real model.

It listens on localhost and speaks the streamed chat completions of OpenAI. A word in the newest order
chooses what it answers, see ANSWERS. The README next to `src` says how to connect NeoPi to it.

    scripted-model.py [--port 18433] [--log FILE]
"""

import argparse
import json
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

# A model needs a moment before its first word, and between words.
FIRST_PAUSE = 0.3
PAUSE = 0.1

QUOTA_ERROR = {
    "error": {
        "message": "You exceeded your current quota, please check your plan and billing details.",
        "type": "insufficient_quota",
        "code": "insufficient_quota",
    }
}


def report(state, note):
    return ("report", {"state": state, "note": note})


def speak(text):
    return ("speak", {"text": text, "purpose": "answer"})


# The word in the order, and the tools that are called for it. After their results the turn ends.
ANSWERS = {
    "library": [report("yes", "It opens at noon.")],
    "aloud": [report("received", "I will read it."), speak("The library opens at noon.")],
    # Goes on for half a minute after this, so that somebody can stop it.
    "detail": [report("received", "This takes a while.")],
}
LONG_ANSWER = [f"Sentence {number}. " for number in range(300)]
# What GRUVE tells by itself has none of these words.
ANSWER_TO_NEWS = [report("holding", "The words are on the screen.")]

# These two answer with a failure instead.
QUOTA = "quota"
LOST_CONNECTION = "vanish"


def read_text(message):
    content = message.get("content") or ""
    if isinstance(content, str):
        return content
    return "".join(part.get("text", "") for part in content)


def split_at_newest_order(messages):
    """Returns the newest message from the user, and how many tool results came after it."""
    results = 0
    for message in reversed(messages):
        if message["role"] == "user":
            return read_text(message), results
        results += message["role"] == "tool"
    return "", results


def find_word(order):
    words = [*ANSWERS, QUOTA, LOST_CONNECTION]
    return next((word for word in words if word in order), None)


class Provider(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    # NeoPi can send several requests at once, and each writes a line.
    log_lock = threading.Lock()
    log_file = sys.stderr

    def log_message(self, format, *arguments):
        """The lines of the server itself say less than the ones below."""

    def note(self, line):
        with self.log_lock:
            print(f"{time.strftime('%H:%M:%S')} {line}", file=self.log_file, flush=True)

    def refuse(self, status, answer):
        body = json.dumps(answer).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def send_part(self, delta, finish_reason=None):
        choice = {"index": 0, "delta": delta, "finish_reason": finish_reason}
        part = {
            "id": "scripted",
            "object": "chat.completion.chunk",
            "created": 0,
            "model": "scripted",
            "choices": [choice],
        }
        self.wfile.write(f"data: {json.dumps(part)}\n\n".encode())
        self.wfile.flush()

    def send_end(self, finish_reason):
        self.send_part({}, finish_reason)
        self.wfile.write(b"data: [DONE]\n\n")
        self.wfile.flush()

    def call_tools(self, calls):
        for index, (tool, arguments) in enumerate(calls):
            call = {
                "index": index,
                "id": f"call_{time.monotonic_ns()}",
                "type": "function",
                "function": {"name": tool, "arguments": json.dumps(arguments)},
            }
            self.send_part({"tool_calls": [call]})
            time.sleep(PAUSE)
        self.send_end("tool_calls")

    def answer(self, word, results):
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Connection", "close")
        self.end_headers()
        self.close_connection = True

        self.send_part({"role": "assistant", "content": ""})
        time.sleep(FIRST_PAUSE)
        if results == 0:
            self.call_tools(ANSWERS.get(word, ANSWER_TO_NEWS))
            return

        for sentence in LONG_ANSWER if word == "detail" else ["Told them."]:
            self.send_part({"content": sentence})
            time.sleep(PAUSE)
        self.send_end("stop")

    def do_POST(self):
        request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        order, results = split_at_newest_order(request["messages"])
        word = find_word(order)
        tools = sorted(tool["function"]["name"] for tool in request.get("tools", []))
        self.note(f"asked about {word or 'news'} after {results} tool results, with {', '.join(tools)}")

        if word == QUOTA:
            self.refuse(429, QUOTA_ERROR)
        elif word == LOST_CONNECTION:
            self.close_connection = True
        else:
            try:
                self.answer(word, results)
            except ConnectionError:
                self.note(f"NeoPi stopped the answer about {word or 'news'}")


def main():
    arguments = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    arguments.add_argument("--port", type=int, default=18433)
    arguments.add_argument("--log", type=argparse.FileType("w"), default=sys.stderr)
    chosen = arguments.parse_args()

    Provider.log_file = chosen.log
    # Only this computer can reach it.
    ThreadingHTTPServer(("127.0.0.1", chosen.port), Provider).serve_forever()


if __name__ == "__main__":
    main()
