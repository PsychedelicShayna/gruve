"""Send each phrase from the listener to an agent, in one session that stays open."""
from __future__ import annotations

import argparse
import re
import sys
import uuid

from .acp import Agent, chosen_agent
from ..core.paths import listener_socket
from ..hear.phrases import receive

INSTRUCTIONS = """\
You are a terminal intent filter.

Input is a live STT segment from a user speaking to a computer-use agent.

Clean transcription artifacts and infer the intended terminal/agent instruction.
If the user dictated a shell command, return the command as text.
If the user asked the agent to do something, return a concise instruction.
Preserve paths, flags, quoted strings, casing, and technical names when clear.
Do not add commentary, markdown fences, explanations, or alternatives.
Return only the text that should be sent to the agent.
"""

SYMBOLS = {
    "new line": "\n", "newline": "\n",
    "double dash": "--", "dash dash": "--", "minus minus": "--",
    "single dash": "-", "hyphen": "-", "dash": "-",
    "forward slash": "/", "slash": "/", "back slash": "\\", "backslash": "\\",
    "dot": ".", "period": ".", "colon": ":", "semi colon": ";", "semicolon": ";",
    "pipe": "|", "bar": "|", "equal sign": "=", "equals": "=", "plus": "+", "underscore": "_", "tilde": "~",
    "dollar sign": "$", "dollar": "$",
    "open quote": '"', "close quote": '"', "quote": '"', "single quote": "'",
}
# The longest first, so that "single quote" is not taken for "quote".
SPOKEN = re.compile(rf"\b({'|'.join(sorted(SYMBOLS, key=len, reverse=True))})\b", re.IGNORECASE)


def write_symbols(text: str) -> str:
    """It cannot know that a path starts anew: "cat slash tmp" becomes "cat/tmp", like "src slash main"."""
    out = SPOKEN.sub(lambda match: SYMBOLS[match[0].lower()], " ".join(text.split()))
    out = re.sub(r" *\n *", "\n", out)
    out = re.sub(r" +([/._:=,;|])", r"\1", out)
    out = re.sub(r"([/._:=|]) +", r"\1", out)
    out = re.sub(r" +(-{1,2}) +", r" \1", out)
    out = re.sub(r" {2,}", " ", out)
    return out.strip()


def parse_args(arguments: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--socket", default=listener_socket())
    parser.add_argument("--terminal", action="store_true", help='write spoken symbols, such as "dash dash", as symbols')
    parser.add_argument("--rewrite", action="store_true", help="first have a model at xAI work out what was meant")
    parser.add_argument("--model", default="grok-4.20-0309-non-reasoning", help="for --rewrite")
    parser.add_argument("--timeout", type=float, default=120, help="for --rewrite, in seconds")
    parser.add_argument("--forever", action="store_true")
    return parser.parse_args(arguments)


def main() -> int:
    ns = parse_args()
    argv, folder = chosen_agent()
    agent = Agent(argv, folder)
    cache_key = str(uuid.uuid4())
    try:
        model = agent.initialize()
        session = agent.new_session(folder)
        print(f"agent ready, model {model or 'unknown'}, session {session}", file=sys.stderr, flush=True)
        for text in receive(ns.socket, ns.forever):
            try:
                if ns.terminal:
                    text = write_symbols(text)
                if ns.rewrite:
                    from ..shape.styles.xai import rewrite
                    text = rewrite(text, model=ns.model, instructions=INSTRUCTIONS, cache_key=cache_key, timeout=ns.timeout)
                if text:
                    print(f"-> {text}", file=sys.stderr, flush=True)
                    agent.prompt(session, text)
            except Exception as exc:
                print(f"agent: {exc}", file=sys.stderr, flush=True)
    finally:
        agent.close()
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (OSError, RuntimeError, ValueError) as exc:
        raise SystemExit(f"agent: {exc}")
