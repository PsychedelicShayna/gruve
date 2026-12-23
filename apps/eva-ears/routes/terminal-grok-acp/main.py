#!/usr/bin/env python3
"""Terminal intent route: socket transcript -> xAI rewrite -> Grok ACP."""

from __future__ import annotations

import argparse
import json
import re
import shlex
import socket
import sys
import uuid
from pathlib import Path


SUPPORT = Path(__file__).resolve().parents[2] / "recipes"
sys.path.insert(0, str(SUPPORT))

from eva_paths import default_socket  # noqa: E402
from socket_grok_acp import AcpClient  # noqa: E402
from socket_xai_rewrite import rewrite_text  # noqa: E402


DEFAULT_ACP_ARGV = (
    "grok agent --no-leader --always-approve "
    "--model grok-composer-2.5-fast stdio"
)

DEFAULT_INSTRUCTIONS = """\
You are Eva's terminal intent filter.

Input is a live STT segment from a user speaking to a computer-use ACP agent.

Clean transcription artifacts and infer the intended terminal/agent instruction.
If the user dictated a shell command, return the command as text.
If the user asked the agent to do something, return a concise instruction.
Preserve paths, flags, quoted strings, casing, and technical names when clear.
Do not add commentary, markdown fences, explanations, or alternatives.
Return only the text that should be sent to the ACP agent.
"""

PHRASE_REPLACEMENTS: tuple[tuple[str, str], ...] = (
    (r"\bnew line\b", "\n"),
    (r"\bnewline\b", "\n"),
    (r"\bdouble dash\b", "--"),
    (r"\bdash dash\b", "--"),
    (r"\bminus minus\b", "--"),
    (r"\bsingle dash\b", "-"),
    (r"\bhyphen\b", "-"),
    (r"\bdash\b", "-"),
    (r"\bslash\b", "/"),
    (r"\bforward slash\b", "/"),
    (r"\bbackslash\b", "\\"),
    (r"\bback slash\b", "\\"),
    (r"\bdot\b", "."),
    (r"\bperiod\b", "."),
    (r"\bcolon\b", ":"),
    (r"\bsemicolon\b", ";"),
    (r"\bsemi colon\b", ";"),
    (r"\bpipe\b", "|"),
    (r"\bbar\b", "|"),
    (r"\bequals\b", "="),
    (r"\bequal sign\b", "="),
    (r"\bplus\b", "+"),
    (r"\bunderscore\b", "_"),
    (r"\btilde\b", "~"),
    (r"\bdollar sign\b", "$"),
    (r"\bdollar\b", "$"),
    (r"\bopen quote\b", '"'),
    (r"\bclose quote\b", '"'),
    (r"\bquote\b", '"'),
    (r"\bsingle quote\b", "'"),
)


def eprint(text: str) -> None:
    print(text, file=sys.stderr, flush=True)


def normalize_for_terminal(text: str) -> str:
    out = text.strip()
    for pattern, replacement in PHRASE_REPLACEMENTS:
        out = re.sub(pattern, replacement, out, flags=re.IGNORECASE)
    out = re.sub(r"\s+([/._:=,;|])", r"\1", out)
    out = re.sub(r"([/._:=|])\s+", r"\1", out)
    out = re.sub(r"\s+(-{1,2})\s+", r" \1", out)
    out = re.sub(r"\s{2,}", " ", out)
    return out.strip()


def segment_text(line: str) -> str | None:
    try:
        seg = json.loads(line)
    except json.JSONDecodeError:
        eprint(f"terminal-grok-acp: ignoring non-JSON line: {line[:80]!r}")
        return None
    if seg.get("label", "speech") != "speech":
        return None
    text = str(seg.get("text") or "").strip()
    return text or None


class TerminalRoute:
    def __init__(self, ns: argparse.Namespace) -> None:
        self.ns = ns
        self.prompt_cache_key = ns.prompt_cache_key or str(uuid.uuid4())
        self.client = AcpClient(shlex.split(ns.acp_argv), ns.cwd, echo=True)
        model = self.client.initialize()
        self.session_id = self.client.new_session(ns.cwd)
        eprint(f"terminal-grok-acp: ACP ready model={model or '?'} session={self.session_id}")

    def close(self) -> None:
        self.client.close()

    def rewrite(self, text: str) -> str:
        normalized = normalize_for_terminal(text)
        if self.ns.skip_api:
            return normalized
        return rewrite_text(
            normalized,
            api=self.ns.api,
            proxy=self.ns.proxy,
            model=self.ns.api_model,
            instructions=self.ns.instructions,
            prompt_cache_key=self.prompt_cache_key,
            timeout=self.ns.timeout,
        ).strip()

    def handle(self, text: str) -> None:
        instruction = self.rewrite(text)
        if not instruction:
            return
        eprint(f"terminal-grok-acp: -> {instruction}")
        self.client.prompt(self.session_id, instruction)


def serve(ns: argparse.Namespace, route: TerminalRoute) -> None:
    sock_path = Path(ns.socket)
    try:
        sock_path.unlink()
    except FileNotFoundError:
        pass
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as server:
        server.bind(ns.socket)
        server.listen(1)
        while True:
            conn, _ = server.accept()
            with conn, conn.makefile("r", encoding="utf-8", errors="replace") as lines:
                for line in lines:
                    text = segment_text(line)
                    if text:
                        try:
                            route.handle(text)
                        except Exception as exc:
                            eprint(f"terminal-grok-acp: {exc}")
            if not ns.forever:
                break
    try:
        sock_path.unlink()
    except FileNotFoundError:
        pass


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Route eva-ears speech into a terminal-oriented Grok ACP session.",
        formatter_class=argparse.RawDescriptionHelpFormatter,
    )
    parser.add_argument("--socket", default=default_socket())
    parser.add_argument("--api", choices=("completions", "responses"), default="completions")
    parser.add_argument("--api-model", default="grok-composer-2.5-fast")
    parser.add_argument("--proxy", action="store_true")
    parser.add_argument("--instructions", default=DEFAULT_INSTRUCTIONS)
    parser.add_argument("--prompt-cache-key", default="")
    parser.add_argument("--timeout", type=int, default=120)
    parser.add_argument("--skip-api", action="store_true")
    parser.add_argument("--acp-argv", default=DEFAULT_ACP_ARGV)
    parser.add_argument("--cwd", default=str(Path.home()))
    parser.add_argument("--forever", action="store_true")
    return parser.parse_args()


def main() -> int:
    ns = parse_args()
    route = TerminalRoute(ns)
    try:
        serve(ns, route)
    finally:
        route.close()
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except BrokenPipeError:
        raise SystemExit(141)
    except KeyboardInterrupt:
        raise
    except Exception as exc:
        eprint("terminal-grok-acp: command failed")
        eprint("")
        eprint("what failed:")
        eprint(f"  {exc}")
        eprint("")
        eprint("what you can try:")
        eprint("  evaroute --set terminal-grok-acp:composer-to-grok")
        eprint("  evaroute --set terminal-grok-acp:grok43-responses")
        eprint("  tail -f ~/.local/share/eva-ears/route.log")
        raise SystemExit(1)
