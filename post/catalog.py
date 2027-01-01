"""What each provider says it offers, kept as a small saved list.

Reading the saved list never uses the network. `refresh` is the only request here. It sends the
saved key and nothing else, and Studio calls it only when a model list is opened. Opening a file,
starting Studio and dictation never call it, and dictation does not read the saved list either.
"""
from __future__ import annotations

from dataclasses import asdict, dataclass
from datetime import datetime
import json
import re
import time
from urllib.parse import quote

from ..core.paths import GRUVE, cache_home
from . import neoproxy

NAMES = {"openai": "OpenAI", "anthropic": "Anthropic", "openrouter": "OpenRouter", "neoproxy": "NeoProxy"}
_URLS = {
    "anthropic": "https://api.anthropic.com/v1/models?limit=100",
    "openai": "https://api.openai.com/v1/models",
    "openrouter": "https://openrouter.ai/api/v1/models",
}
# The OpenRouter addresses that a text endpoint can call.
_TEXT_ENDPOINTS = {"/api/v1/chat/completions", "/api/v1/responses"}
_LIMIT = 8 * 1024 * 1024
_PAGES = 10


@dataclass(frozen=True, slots=True)
class Entry:
    """One model. None for efforts or thinking means the provider did not say."""
    id: str
    name: str
    created: float | None = None
    efforts: tuple[str, ...] | None = None
    thinking: tuple[str, ...] | None = None


class Unavailable(RuntimeError):
    """Why a list could not be fetched, as a plain clause. `advice` is what would help, if anything."""

    def __init__(self, reason, advice=""):
        super().__init__(reason)
        self.advice = advice


def _path(provider):
    return cache_home() / GRUVE / "models" / f"{provider}.json"


def _word(value, limit=200):
    return isinstance(value, str) and 0 < len(value) <= limit and value.isprintable()


def _words(values):
    return tuple(v for v in values if _word(v, 40))


def _supported(group):
    return isinstance(group, dict) and group.get("supported") is True


def _anthropic(item):
    capabilities = item.get("capabilities")
    capabilities = capabilities if isinstance(capabilities, dict) else {}
    efforts = thinking = None
    effort = capabilities.get("effort")
    if isinstance(effort, dict) and isinstance(effort.get("supported"), bool):
        efforts = _words(k for k, v in effort.items() if _supported(v)) if effort["supported"] else ()
    kinds = capabilities.get("thinking")
    if isinstance(kinds, dict) and isinstance(kinds.get("supported"), bool):
        types = kinds.get("types")
        if not kinds["supported"]:
            thinking = ()
        elif isinstance(types, dict):
            thinking = _words(k for k, v in types.items() if _supported(v))
    try:
        created = datetime.fromisoformat(item.get("created_at")).timestamp()
    except (TypeError, ValueError):
        created = None
    return Entry(item["id"], item.get("display_name"), created, efforts, thinking)


def _openai(item):
    # This list gives an id, a date and an owner. It does not say what a model can do.
    return Entry(item["id"], "", item.get("created"))


def _openrouter(item):
    # Keep only what can answer with text, by the two fields that say so. An entry without them stays.
    endpoints = item.get("endpoints")
    if isinstance(endpoints, list) and not _TEXT_ENDPOINTS.intersection(e for e in endpoints if isinstance(e, str)):
        return None
    architecture = item.get("architecture")
    outputs = architecture.get("output_modalities") if isinstance(architecture, dict) else None
    if isinstance(outputs, list) and "text" not in outputs:
        return None
    reasoning = item.get("reasoning")
    efforts = reasoning.get("supported_efforts") if isinstance(reasoning, dict) else None
    return Entry(item["id"], item.get("name"), item.get("created"),
                 _words(efforts) if isinstance(efforts, list) else None)


_READ = {"anthropic": _anthropic, "openai": _openai, "openrouter": _openrouter, "neoproxy": _openai}


def _entries(provider, items):
    """The usable entries of a provider's reply, newest first."""
    result, seen = [], set()
    for item in items:
        if not isinstance(item, dict) or not _word(item.get("id")) or item["id"] in seen:
            continue
        entry = _READ[provider](item)
        if entry is None:
            continue
        seen.add(entry.id)
        name = entry.name if _word(entry.name) else entry.id
        created = entry.created
        if type(created) not in (int, float) or not 0 < created < 1e11:
            created = None
        result.append(Entry(entry.id, name, created, entry.efforts, entry.thinking))
    return sorted(result, key=lambda e: -(e.created or 0))[:5000]


def saved(provider):
    """The saved list and when it was fetched. An absent or damaged file is an empty list."""
    try:
        with _path(provider).open("rb") as stream:
            data = json.loads(stream.read(_LIMIT))
        when = data["fetched"]
        if type(when) not in (int, float):
            raise ValueError
        entries = []
        for item in data["models"]:
            efforts, thinking = item["efforts"], item["thinking"]
            entry = Entry(item["id"], item["name"], item["created"],
                          None if efforts is None else _words(efforts),
                          None if thinking is None else _words(thinking))
            if not _word(entry.id) or not _word(entry.name):
                raise ValueError
            entries.append(entry)
        return entries, float(when)
    except (OSError, ValueError, KeyError, TypeError, AttributeError, RecursionError):
        return [], None


def models(provider):
    """The saved list, newest first. This never uses the network."""
    return saved(provider)[0]


def match(entries, name):
    """The entry for a name. A short name also finds its dated snapshot, such as name-20251001."""
    for entry in entries:
        if entry.id == name:
            return entry
    dated = re.compile(re.escape(name) + r"-\d{8}") if name else None
    return next((entry for entry in entries if dated and dated.fullmatch(entry.id)), None)


def find(provider, name):
    """What the saved list says about one model, or None when it does not list it."""
    return match(models(provider), name)


def _fetch(provider, key):
    """Every page of the provider's list. Sends the key and no text of the user's."""
    import httpx
    if provider == "anthropic":
        headers = {"x-api-key": key, "anthropic-version": "2023-06-01"}
    else:
        headers = {"authorization": "Bearer " + key}
    if provider == "neoproxy":
        url = neoproxy.place().url + "/models"
    else:
        url = _URLS[provider]
    name, items = NAMES[provider], []
    try:
        with httpx.Client(trust_env=False, timeout=20, verify=neoproxy.trust(url)) as client:
            for _ in range(_PAGES):
                with client.stream("GET", url, headers=headers) as reply:
                    if reply.status_code in (401, 403):
                        raise Unavailable(f"{name} did not accept the saved key")
                    if reply.status_code != 200:
                        raise Unavailable(f"{name} did not send its list")
                    raw = bytearray()
                    for chunk in reply.iter_bytes():
                        raw.extend(chunk)
                        if len(raw) > _LIMIT:
                            raise ValueError
                page = json.loads(raw)
                items.extend(page["data"])
                last = page.get("last_id")
                if provider != "anthropic" or page.get("has_more") is not True or not _word(last):
                    break
                url = _URLS[provider] + "&after_id=" + quote(last, safe="")
    except (OSError, httpx.HTTPError):
        raise Unavailable(f"{name} could not be reached") from None
    except (ValueError, KeyError, TypeError, RecursionError):
        raise Unavailable(f"{name} did not send a usable list") from None
    return items


def refresh(provider):
    """Ask the provider for its list and save it. This is the only request in this module.

    Only Studio calls this, when a model list is opened. Raises Unavailable with a plain reason.
    """
    from ..core.files import save
    from ..core.signin.keys import load_key
    if provider not in NAMES:
        raise Unavailable("This provider has no list")
    try:
        key = load_key(provider)
    except RuntimeError:
        raise Unavailable(f"No {NAMES[provider]} key is saved", f"Add one with: gruve keys set {provider}") from None
    entries = _entries(provider, _fetch(provider, key))
    if not entries:
        raise Unavailable(f"{NAMES[provider]} did not send a usable list")
    try:
        # The file is private and replaced in one step. It holds names and dates, never the key.
        save(_path(provider), json.dumps(dict(fetched=time.time(), models=[asdict(e) for e in entries])))
    except OSError:
        raise Unavailable("The list could not be saved") from None
    return entries
