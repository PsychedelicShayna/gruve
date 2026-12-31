"""A saved model list for tests, shaped like the live ones. Nothing is read from disk or fetched."""
from unittest.mock import patch

from . import catalog
from .catalog import Entry

_LEVELS = ("low", "medium", "high", "xhigh", "max")
LISTED = {
    "anthropic": [
        Entry("claude-sonnet-5-6", "Claude Sonnet 5.6", 1797800000.0, _LEVELS, ("adaptive",)),
        Entry("claude-opus-5-6", "Claude Opus 5.6", 1797800000.0, _LEVELS, ("adaptive",)),
        Entry("claude-haiku-5-5", "Claude Haiku 5.5", 1791396000.0, _LEVELS, ("adaptive", "disabled")),
        Entry("claude-sonnet-5-5", "Claude Sonnet 5.5", 1790553600.0, _LEVELS, ("adaptive", "between_tools")),
        Entry("claude-opus-5-5", "Claude Opus 5.5", 1790007840.0, _LEVELS, ("adaptive",)),
        Entry("claude-opus-4-6", "Claude Opus 4.6", 1770163200.0, ("low", "medium", "high", "max"),
              ("enabled", "adaptive", "disabled")),
        Entry("claude-haiku-4-5-20251001", "Claude Haiku 4.5", 1760486400.0, (), ("enabled", "disabled")),
    ],
    "openai": [
        Entry("gpt-6.3-astra", "gpt-6.3-astra", 1796595975),
        Entry("gpt-6-luna", "gpt-6-luna", 1789406102),
        Entry("text-embedding-3-small", "text-embedding-3-small", 1705948997),
    ],
    "openrouter": [
        Entry("anthropic/claude-opus-5.6", "Anthropic: Claude Opus 5.6", 1797900000, _LEVELS),
        Entry("openai/gpt-6-luna", "OpenAI: GPT-6 Luna", 1790100786, (*_LEVELS, "none")),
    ],
}


def listed(case, lists=LISTED, when=1798000000.0):
    """For the rest of a test, the saved lists are these. Pass {} for a machine that has none."""
    return case.enterContext(patch.object(
        catalog, "saved", side_effect=lambda provider: (list(lists.get(provider, ())), when if provider in lists else None)))
