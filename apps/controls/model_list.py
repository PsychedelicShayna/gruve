"""A provider's model list for a form: the saved copy at once, a fresh one in the background."""
from threading import Thread
import time

from PySide6.QtCore import QObject, Signal
from shiboken6 import isValid

from ...post import catalog
from ...shape.filters import source_files

FRESH = 60  # Seconds. Opening the form again within this time does not ask again.


class Lister(QObject):
    """Asks a provider for its list without holding up the window.

    This is the only place Studio starts that request, and only a model form calls it, when the
    person opens the form or its list. The request carries the saved key and nothing else.
    """
    listed = Signal(str, str, str)  # The provider, why it failed if it did, and what would help.

    def __init__(self, parent=None):
        super().__init__(parent)
        self.asking = set()
        self.listed.connect(lambda provider, *_: self.asking.discard(provider))

    def ask(self, provider):
        """Start one request. False when one is under way or the saved list is a minute old at most."""
        when = catalog.saved(provider)[1]
        if provider in self.asking or provider not in catalog.NAMES or when and 0 <= time.time() - when < FRESH:
            return False
        self.asking.add(provider)

        def work():
            reason = advice = ""
            try:
                catalog.refresh(provider)
            except catalog.Unavailable as problem:
                reason, advice = str(problem), problem.advice
            except Exception:  # Its text could hold anything, so it is not shown.
                reason = f"{catalog.NAMES[provider]} did not send a usable list"
            try:
                if isValid(self):
                    self.listed.emit(provider, reason, advice)
            except RuntimeError:
                pass  # The form was closed meanwhile. The list is saved for next time.

        Thread(target=work, daemon=True, name="GRUVE model list").start()
        return True


def efforts(entry):
    """The effort levels to offer: what the model supports when the list says, else all of them."""
    return [level for level in source_files._OPTIONS["effort"]
            if entry is None or entry.efforts is None or level in entry.efforts]


def thinking(entry):
    """The thinking settings to offer, by the same rule."""
    return [kind for kind in source_files._OPTIONS["thinking"]
            if entry is None or entry.thinking is None or kind in entry.thinking]


def age(when):
    seconds = max(0, time.time() - when)
    for size, unit in ((86400, "day"), (3600, "hour"), (60, "minute")):
        if seconds >= 1.5 * size:
            return f"{round(seconds / size)} {unit}s ago"
    return "a moment ago"


def describe(provider, count, when=None, *, asking=False, reason="", advice=""):
    """One plain line about the list: where it is from, or why it is short."""
    name = catalog.NAMES[provider]
    if reason and count:
        return f"{reason}. This list is from {age(when)}."
    if reason:
        return f"{reason}, so there is no list. " + (f"{advice}. " if advice else "") + "Any name can be typed."
    if asking:
        return f"{count} models from {name}. Checking for new ones…" if count else f"Asking {name} for its models…"
    return f"{count} models from {name}, newest first. Any name can be typed."
