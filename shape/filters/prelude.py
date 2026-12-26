"""Small helpers for single-script GRUVE text filters."""
import sys


def filter_text(transform):
    """Read one complete transcript, apply str -> str once and emit no extra newline."""
    sys.stdout.write(transform(sys.stdin.read()))


def unwrap_transcript(reply: str) -> str:
    """Trim a cleanup reply and remove the optional outer transcript tags."""
    return reply.strip().removeprefix('<transcript>').removesuffix('</transcript>').strip()
