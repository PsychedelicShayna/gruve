"""A private, bounded list of dictations, independent of the clipboard."""
import contextlib
import fcntl
import json
import os
import uuid

from ..core.files import save


LIMIT = 100


class History:
    def __init__(self, state):
        self.path = state.with_name("dictations.json")

    def enabled(self):
        try:
            self.path.with_name('no-history').lstat()
        except FileNotFoundError:
            return True
        except OSError:
            return False
        return False

    def configure(self, home, runtime, enabled=None):
        """Tell the running controller, or change this profile directly when offline."""
        from ..core.control import request
        try:
            status = request(runtime, dict(command='status'), connect=1, reply=5)
        except (FileNotFoundError, ConnectionRefusedError):
            if enabled is not None:
                self.set_enabled(home, enabled)
            return self.enabled()
        if 'history_enabled' not in status:
            raise ValueError('Restart the older GRUVE service before changing history storage')
        operation = 'get-history' if enabled is None else 'set-history'
        reply = request(runtime, dict(command=operation, enabled=enabled, root=str(home.root.resolve()),
                                      state=str(self.path.parent.resolve())), connect=1, reply=5)
        return reply['history_enabled']

    def set_enabled(self, home, enabled):
        """Change future retention only at a boundary between recordings."""
        from ..shape.filters import chain
        if type(enabled) is not bool:
            raise ValueError('Choose whether to save dictation history')
        home.root.mkdir(mode=0o700, parents=True, exist_ok=True)
        marker = self.path.with_name('no-history')
        with contextlib.ExitStack() as lock:
            try:
                lock.enter_context(chain.scripts_in_use(home, replacing=True))
            except ValueError:
                raise ValueError('Finish pending dictations before changing history storage') from None
            if enabled:
                marker.unlink(missing_ok=True)
            else:
                save(marker, 'Do not save new transcripts or dictation history.\n')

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
        if not self.enabled():
            return None
        ident = uuid.uuid4().hex
        row = dict(id=ident, started=started, engine=engine, preset=preset,
                   raw=text, text=text, status="Processing")
        if clip:
            row["clip"] = clip
        self._change(lambda rows: [row, *rows])
        return ident

    def update(self, ident, status, text=None, result=None):
        if not self.enabled():
            return False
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


class Recovery:
    """Bound failures and pending insertions separately. Status contains metadata only."""
    def __init__(self):
        self._entries = {}

    def add(self, started, engine, preset, raw, text, *, incomplete=False, claimed=False):
        ident = uuid.uuid4().hex
        record = dict(id=ident, started=started, engine=engine, preset=preset,
                      incomplete=incomplete, awaiting_insert=claimed)
        self._entries[ident] = (record, raw, text)
        same_kind = [key for key, (meta, _, _) in self._entries.items() if meta['awaiting_insert'] == claimed]
        if len(same_kind) > 3:
            del self._entries[same_kind[0]]
        return ident

    def descriptions(self):
        return [item[0].copy() for item in reversed(self._entries.values())]

    def request(self, request):
        ident = request.get('id')
        if not isinstance(ident, str) or ident not in self._entries:
            raise ValueError('That unsent result is no longer in memory')
        if request['command'] == 'discard-unsent':
            del self._entries[ident]
            return dict(discarded=True)
        _, raw, text = self._entries[ident]
        return dict(text=raw if request.get('raw') is True else text)
