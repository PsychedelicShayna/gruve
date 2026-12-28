"""A private, bounded list of dictations, independent of the clipboard."""
import fcntl
import json
import os
import uuid

from ..core.files import save


LIMIT = 100


class History:
    def __init__(self, state):
        self.path = state.with_name("dictations.json")

    def recent(self):
        # Show start order even if the last result to arrive was very late.
        return sorted(self._saved(), key=lambda row: row["started"], reverse=True)

    def _saved(self):
        try:
            rows = json.loads(self.path.read_text(encoding="utf-8"))
        except FileNotFoundError:
            return []
        if not isinstance(rows, list) or not all(isinstance(r, dict) and "id" in r for r in rows):
            raise ValueError("Invalid dictation history")
        return rows

    def _change(self, edit):
        self.path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
        # A menu can clear the history while a filter is still running.
        with open(self.path.with_suffix(".lock"), "a",
                  opener=lambda p, flags: os.open(p, flags | os.O_NOFOLLOW, 0o600)) as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            # Retention follows save order. Trimming by start date could
            # immediately discard the result of a retry-paused recording.
            rows = edit(self._saved()) if edit else []
            save(self.path, json.dumps(rows[:LIMIT], ensure_ascii=False))

    def start(self, started, engine, preset, text, clip=None):
        ident = uuid.uuid4().hex
        row = dict(id=ident, started=started, engine=engine, preset=preset,
                   raw=text, text=text, status="Processing")
        if clip:
            row["clip"] = clip
        self._change(lambda rows: [row, *rows])
        return ident

    def update(self, ident, status, text=None, result=None):
        found = False

        def edit(rows):
            nonlocal found
            for index, row in enumerate(rows):
                if row["id"] == ident:
                    found = True
                    row["status"] = status
                    if result:
                        row.update(result)
                    if text is not None:
                        row["text"] = text
                    rows.insert(0, rows.pop(index))
                    break  # Never restore a cleared or expired entry.
            return rows
        self._change(edit)
        return found

    def clear(self):
        self._change(None)

    def clear_finished(self, reviewed):
        """Clear only completed versions the user saw. Filters may finish during confirmation."""
        approved = {row["id"]: row for row in reviewed if row["status"] not in ("Processing", "Waiting")}
        self._change(lambda rows: [row for row in rows if row != approved.get(row["id"])])

    def text(self, ident, *, raw=False):
        for row in self.recent():
            if row["id"] == ident:
                return row["raw" if raw else "text"]
        raise ValueError("That dictation is no longer in history")

    def copy(self, ident, *, raw=False):
        from ..deliver.desktop import copy_clipboard
        copy_clipboard(self.text(ident, raw=raw))
