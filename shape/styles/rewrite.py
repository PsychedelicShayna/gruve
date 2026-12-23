"""Rewrite each phrase from the listener in a style, then paste, type or print it."""
from __future__ import annotations

import argparse
import sys
import tomllib
import uuid
from pathlib import Path

from .xai import rewrite
from ...core.paths import listener_socket
from ...deliver.desktop import ACTION_MAP, handle_text
from ...hear.phrases import receive

STYLES = Path(__file__).with_name("styles.toml")


def named(config: dict, table: str, name: str):
    try:
        return config[table][name]
    except KeyError:
        raise ValueError(f"no {name!r} under [{table}]; there are: {', '.join(config.get(table, {}))}") from None


def parse_args(arguments: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(prog="python3 -m gruve.shape.styles.rewrite", description=__doc__)
    parser.add_argument("--config", type=Path, default=STYLES, help="styles and models; default %(default)s")
    parser.add_argument("--profile", help="the model to use, by its name in the settings")
    parser.add_argument("--style")
    parser.add_argument("--timeout", type=float, default=120)
    parser.add_argument("--text", help="rewrite this and stop, instead of waiting for phrases")
    parser.add_argument("--list", action="store_true", help="show the styles and profiles")
    parser.add_argument("--socket", default=listener_socket())
    parser.add_argument("--action", choices=sorted(ACTION_MAP), action="append", help="may be repeated; default print")
    parser.add_argument("--recognize-trailing-key", action="store_true")
    parser.add_argument("--trailing-key-mode", choices=("keep-prefix", "command-only"), default="keep-prefix",
                        help="keep-prefix keeps text before a trailing key word; command-only drops the whole phrase")
    parser.add_argument("--forever", action="store_true")
    return parser.parse_args(arguments)


def main() -> int:
    ns = parse_args()
    config = tomllib.loads(ns.config.read_text(encoding="utf-8"))
    if ns.list:
        print("styles:", *config["styles"])
        print("profiles:", *config["profiles"])
        return 0
    model = named(config, "profiles", ns.profile or config["defaults"]["profile"])["model"]
    instructions = named(config, "styles", ns.style or config["defaults"]["style"]).strip()
    actions = [ACTION_MAP[name] for name in ns.action or ["print"]]
    cache_key = str(uuid.uuid4())

    def handle(text: str) -> None:
        if text := rewrite(text, model=model, instructions=instructions, cache_key=cache_key, timeout=ns.timeout):
            handle_text(text, actions, ns.recognize_trailing_key, ns.trailing_key_mode)

    if ns.text is not None:
        handle(ns.text)
        return 0
    for text in receive(ns.socket, ns.forever):
        try:
            handle(text)
        except Exception as exc:
            print(f"rewriting: {exc}", file=sys.stderr, flush=True)
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (OSError, RuntimeError, ValueError, KeyError) as exc:
        raise SystemExit(f"rewriting: {exc}")
