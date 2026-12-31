"""Review one saved pipeline, show which recordings it reaches, then ask the recorder to apply it.

The recorder decides whether a recording can still switch. This page only shows its answer.
"""
from dataclasses import dataclass
from pathlib import Path

from PySide6.QtCore import QTimer, Qt, Signal
from PySide6.QtWidgets import QFrame, QWidget

from .launcher_rows import NowNext, announce
from .launcher_status import delivery_name, disclosure, effect, keeps, landing, recording, route
from .theme import Button, GOLD, INK, MINT, MUTED, RED, box, label, line, note
from .ui import Page
from ...core.control import request
from ...core.process import detach
from ...service import choices
from ...shape.filters import chain

COMMAND = str(Path(__file__).resolve().parents[2] / "service/bin/gruve")


@dataclass(frozen=True)
class Review:
    choice: dict
    active: dict | None  # What the next recording uses, when it can still be read.
    usable: bool  # Luna's approval belongs to one selection. The same name can need it again.


def active_plan(home):
    try:
        return choices.review(home, home.preset())
    except (OSError, ValueError):
        return None  # An unreadable selection can still be replaced.


def inspect(home, name, method=None):
    """Read saved files only. Run this away from the Qt thread."""
    choice = choices.review(home, name, method)
    active = active_plan(home)
    usable = active is not None
    if active and active["editing"] != "off":
        try:
            home.resolve()
        except (OSError, ValueError):
            usable = False
    return Review(choice, active, usable)


def unattended(home, runtime, message):
    """Change the next recording directly only when no recorder is there to ask."""
    try:
        return request(runtime, message, connect=1)
    except (FileNotFoundError, ConnectionRefusedError):
        return choices.offline(home, message)


def submit(page, message, done, **kwargs):
    session = page.session
    if session.data:
        session.command(message, done, owner=page, change="Post-processor", **kwargs)
    else:
        home, runtime = session.home, session.runtime
        session.run(lambda: unattended(home, runtime, message), done, owner=page, change="Post-processor", **kwargs)


class Apply(Button):
    """Shift+Enter means the next recording only, even while this button has the focus."""

    def __init__(self, apply):
        super().__init__("Use for dictation", apply, "primary")
        self.apply = apply

    def keyPressEvent(self, event):
        if event.key() in (Qt.Key_Return, Qt.Key_Enter) and event.modifiers() & Qt.ShiftModifier:
            self.apply(True)
        else:
            super().keyPressEvent(event)


class Decision(QFrame):
    """The effect, any consent and Apply for one choice. Reviewing never changes anything."""
    settled = Signal()
    landed = Signal(dict)

    def __init__(self, page, edit=None, explain=None):
        super().__init__()
        self.page, self.session, self.home = page, page.session, page.home
        self.explain = explain or (lambda message: message)
        self.setObjectName("panel")
        self.name = self.method = None
        self.review = self.take = self.forecast = self.pinned = self.intent = None
        self.problem = self.message = ""
        self.pending = self.limited = False
        self.turn = self.asked = 0
        self.seen = self.edge = None
        body = box(self, vertical=True, gap=7, margin=(16, 11, 16, 12))
        self.effect = label("", 15, INK, 500, wrap=True)
        self.words = note()
        self.result = note("", MINT)
        body.addWidget(self.effect)
        body.addWidget(self.words)
        body.addWidget(self.result)
        self.use = Apply(self.apply)
        self.next_only = Button("Start with next recording   ⇧↵", lambda: self.apply(True),
                                name="Start with next recording")
        self.buttons = QWidget()
        row = box(self.buttons)
        row.addWidget(self.use)
        row.addWidget(self.next_only)
        row.addStretch()
        self.edit = Button("Edit timeline", edit)
        if edit:
            row.addWidget(self.edit)
        body.addWidget(self.buttons)
        self.card = QWidget()
        consent = box(self.card, vertical=True, gap=9)
        self.question = label("", 16, GOLD, 500, wrap=True)
        self.terms = label("", 14, INK, wrap=True)
        self.decline = Button("Not now", self.withdraw)
        self.approve = Button("Approve and apply", self.accept)
        consent.addWidget(self.question)
        consent.addWidget(self.terms)
        consent.addLayout(line(self.decline, None, self.approve))
        body.addWidget(self.card)
        self.card.hide()
        self.next_only.hide()
        self.result.hide()
        self.session.changed.connect(self.follow)
        self.refresh()

    # What is being considered

    def choose(self, name, method=None, *, message=""):
        """Review a saved pipeline, or None to turn processing off."""
        self.name, self.method = name, method
        self.intent = self.pinned = None
        self.card.hide()
        self.say(message)
        self.reread()

    def reread(self):
        self.turn += 1
        self.asked += 1  # An answer about the previous choice says nothing about this one.
        turn, home, name, method = self.turn, self.home, self.name, self.method
        self.review = self.forecast = None
        self.problem = ""
        self.refresh()

        def done(review):
            if turn == self.turn:
                self.review = review
                self.check()

        def failed(message):
            if turn == self.turn:
                self.problem = self.explain(message)
                self.finish()

        self.page.run(lambda: inspect(home, name, method), done, failed=failed)

    def front(self):
        """What the recorder's answer depends on. The same values need no new question."""
        data = self.session.data
        take = recording(data)
        return bool(data), take and tuple(take.get(key) for key in (
            "id", "started", "begun", "delivering", "plan_revision", "state"))

    def follow(self, *_):
        """Ask again once the recording in front has moved on, but only while this is on screen."""
        if self.isVisible() and self.review and not self.pending and self.front() != self.seen:
            self.check()

    def showEvent(self, event):
        super().showEvent(event)
        self.follow()

    def check(self):
        """The recorder previews the switch it would make. This writes nothing."""
        self.seen = self.front()
        self.take = self.pinned or recording(self.session.data)
        self.asked += 1
        asked = self.asked
        if not self.take or not self.session.data:
            self.take = self.forecast = None
            self.finish()
            return
        self.refresh()

        def done(forecast):
            if asked == self.asked:
                self.forecast = forecast
                self.finish()

        def failed(message):
            if asked == self.asked:
                self.forecast = dict(applied="next", reason=message)
                self.finish()

        self.session.command(self.request(self.take, preview=True), done, owner=self.page, failed=failed)

    def request(self, take, **options):
        # An untouched delivery method stays with the recording that started with it.
        return choices.command(self.home, self.review.choice, current=take, keep_delivery=self.method is None, **options)

    def finish(self):
        self.refresh()
        self.settled.emit()
        intent, self.intent = self.intent, None
        if intent is not None and self.ready:
            self.apply(intent)

    @property
    def ready(self):
        return bool(self.review and not self.problem and not self.pending and (self.forecast or not self.take))

    @property
    def switches(self):
        return bool(self.take and self.forecast and self.forecast["applied"] == "current")

    @property
    def next_same(self):
        """The next recording already uses this exact version, with its approval intact."""
        return bool(self.review and self.review.active and self.review.usable
                    and self.review.active["plan_revision"] == self.review.choice["plan_revision"])

    @property
    def same(self):
        """Nothing is left to change, for the recording in front or the next one."""
        version = self.review and self.review.choice["plan_revision"]
        return self.next_same and (not self.take or self.take.get("plan_revision") == version
                                   or bool(self.forecast) and not self.switches)

    # What she sees

    def say(self, text, color=MINT):
        self.message = text
        self.result.setText(text)
        self.result.setStyleSheet(f"background:transparent; color:{color}")
        self.result.setVisible(bool(text))

    def refresh(self):
        title, enabled, next_only = "Use for dictation", False, False
        words, color = "", MUTED
        if self.problem:
            text, color = self.problem, RED
        elif self.pending:
            text = "Applying…"
        elif not self.review:
            text = "Reading its steps…"
        else:
            choice, active = self.review.choice, self.review.active
            before = self.take if self.take and "step_info" in self.take else active
            words = (disclosure(choice["step_info"], before and before.get("step_info")) if self.name
                     else "No step runs. Your words arrive as recognized.")
            text = effect(choice, self.take, self.forecast)
            if self.same and self.take and self.take.get("plan_revision") != choice["plan_revision"]:
                words, color, title = "" if self.message else text, MINT, "Next recording"
                text = "Set for your next recording."
            elif self.same:
                text, color, title = "Already in use." if self.name else "Processing is already off.", MINT, "In use"
            else:
                enabled = self.ready
                next_only = self.switches and not self.next_same
                color = MINT if self.switches else GOLD if self.take and self.forecast else INK
                title = "Use now" if self.switches else "Use from next recording" if self.take else "Use for dictation"
        self.effect.setText(text)
        self.effect.setStyleSheet(f"background:transparent; color:{color}")
        self.words.setText(words)
        self.words.setVisible(bool(words))
        self.use.setText(title + ("   ↵" if enabled else ""))
        self.use.setAccessibleName(f"{title}. {self.name or 'Processing off'}")
        self.use.setAccessibleDescription(f"{text} {words}".strip())
        self.use.setEnabled(enabled)
        self.next_only.setVisible(next_only)
        self.buttons.setVisible(self.card.isHidden())
        self.approve.setEnabled(not self.pending)
        edge = RED if self.problem else GOLD if enabled or not self.card.isHidden() else "#303e52"
        if edge != self.edge:
            self.edge = edge
            self.setStyleSheet(f"QFrame#panel {{ border:1px solid {edge}; }}")

    # Applying

    def apply(self, next_only=False):
        if self.pending or not self.card.isHidden():
            return
        if not self.ready:
            # Enter can arrive before a quick review ends. Keep it for this choice only.
            if not self.problem:
                self.intent = next_only
            return
        if self.same:
            self.page.shell.notify(self.effect.text(), MINT)
            return
        choice = self.review.choice
        if choice["consent"] or choice["action"]:
            self.ask(next_only)
        else:
            self.commit(next_only)

    def ask(self, next_only):
        """Hold this recording while she reads. A step that starts meanwhile lands on the next one."""
        choice = self.review.choice
        self.pinned, self.limited = self.take, next_only
        if choice["action"]:
            command = choice["step_info"][-1]["name"].rpartition("/")[2]
            self.question.setText(f"Let {command} act on your words?")
            self.terms.setText(f"This post-processor ends in a command. {command} runs as you with the finished text. "
                               "Nothing is pasted, and the command decides what happens to your words.")
            self.approve.setText("Allow and apply")
        else:
            self.question.setText(f"Let Luna send your words to OpenAI with {self.name}?")
            self.terms.setText(choice["consent"])
            self.approve.setText("Send to OpenAI and apply")
        self.approve.setAccessibleName(self.approve.text())
        self.decline.setAccessibleDescription(f"{self.question.text()} {self.terms.text()}")
        self.card.show()
        self.refresh()
        self.decline.setFocus()
        announce(self, self.question.text())
        QTimer.singleShot(0, self, self.reveal)

    def reveal(self):
        self.page.ensureWidgetVisible(self.approve)

    def withdraw(self):
        self.pinned = None
        self.card.hide()
        self.say("Nothing changed.", MUTED)
        self.check()
        if self.page.initial is not None:
            self.page.initial.setFocus()

    def accept(self):
        if not self.pending and self.review:
            self.commit(self.limited, approved=True)

    def commit(self, next_only, approved=False):
        choice, name, method = self.review.choice, self.name, self.method
        take = None if next_only else self.take
        kept = self.take
        expected = self.switches and not next_only
        message = self.request(take, allow_luna=approved and choice["editing"] != "off",
                               allow_action=approved and choice["action"],
                               separate_preview=True if approved and choice["editing"] == "preview" else None)
        self.pending = True
        self.refresh()

        def done(result):
            text = landing(name, None if next_only else kept, result)
            if next_only and kept:
                text += " " + keeps(kept, "")
            if method:
                text += f" Your words are delivered with {delivery_name(method)}."
            late = expected and result["applied"] != "current"
            self.close_card()
            self.say(text, GOLD if late else MINT)
            announce(self, text)
            self.landed.emit(dict(result, name=name, text=text, late=late))
            self.session.saved.emit()

        def failed(error):
            self.close_card()
            self.say(error, RED)
            announce(self, error)

        def cleanup():
            self.pending = False
            self.reread()

        submit(self.page, message, done, failed=failed, finally_=cleanup)

    def close_card(self):
        self.pinned = None
        if not self.card.isHidden():
            self.card.hide()
            if self.page.initial is not None and self.page.shell.current is self.page:
                self.page.initial.setFocus()


class Owner(Page):
    """What a timeline can ask of the page that opened it."""

    def edit_named(self, name, *, python=False):
        from .timeline import Timeline
        self.shell.open(Timeline, name, self, python=python)

    def apply_named(self, name, done=None):
        """Apply a saved pipeline from another page.

        With nothing recording and no consent to ask, this applies at once. Otherwise a small
        page shows the choice first. `done` receives the result with its `text` when it lands.
        """
        caller, home = self.shell.current, self.home

        def ask():
            if self.shell.current is caller:
                self.shell.open(ApplyPage, name, done)

        def reviewed(review):
            choice, active = review.choice, review.active
            if recording(self.session.data) or choice["consent"] or choice["action"]:
                ask()
            elif review.usable and active and active["plan_revision"] == choice["plan_revision"]:
                self.shell.notify(f"{name} is already in use")
            else:
                submit(self, choices.command(home, choice, keep_delivery=True), landed)

        def landed(result):
            text = landing(name, None, result)
            self.shell.notify(text)
            self.session.saved.emit()
            if done:
                done(dict(result, name=name, text=text, late=False))

        if recording(self.session.data):
            ask()
        else:
            self.run(lambda: inspect(home, name), reviewed)

    def launch(self, args):
        command = [COMMAND, "--config", str(self.session.config), "--state", str(self.session.state),
                   "--runtime", str(self.session.runtime), *args]

        def start():
            if args[0] == "studio":
                chain.load(self.home, args[-1])
            detach(command)

        self.run(start, lambda _: self.shell.notify("Opening in your browser…" if args[0] == "studio"
                                                    else "Starting the classic manager…"))

    def studio(self, python, name=None):
        """The browser editor for one pipeline."""
        if name := name or self.picker.currentData():
            self.launch(["studio", *(["--python"] if python else []), "--", name])

    def classic(self):
        self.launch(["filters", "--classic"])


class ApplyPage(Page):
    """One pipeline, opened from its timeline when there is something to decide."""
    title = "Use for dictation"
    width_hint = 660
    height_hint = 460
    hint = "↵  Use for dictation      ⇧↵  Start with next recording      Esc  Back without a change"

    def __init__(self, shell, name, done=None):
        super().__init__(shell)
        self.name, self.done = name, done
        self.strip = NowNext()
        self.body.addWidget(self.strip)
        self.body.addWidget(label(name, 21, weight=500, wrap=True))
        self.steps = note("Reading its steps…")
        self.body.addWidget(self.steps)
        self.decision = Decision(self)
        self.initial = self.decision.use
        self.body.addWidget(self.decision)
        self.decision.settled.connect(self.show_state)
        self.decision.landed.connect(self.finish)
        self.session.changed.connect(lambda _: self.show_state())
        self.show_state()
        self.decision.choose(name)

    def show_state(self):
        review = self.decision.review
        self.strip.show_state(recording(self.session.data), self.home.preset(), review and review.active)
        if review:
            steps = review.choice["step_info"]
            detail = route(steps, review.choice["editing"])
            if len(steps) == 1 and steps[0]["kind"] == "graph":
                detail = "GRUVE pastes only when the graph requests it."
            elif len(steps) == 1 and steps[0]["kind"] == "function":
                detail = "This function returns a result. Use it in a graph with Paste to deliver the text."
            self.steps.setText(detail)
            self.steps.setVisible(detail != self.name)
            if self.shell.current is self and self.decision.use.isEnabled() and self.decision.card.isHidden():
                self.decision.use.setFocus()

    def finish(self, result):
        shell, done = self.shell, self.done
        if shell.current is self:
            shell.back()
        shell.notify(result["text"], GOLD if result["late"] else MINT, 7000)
        if done:
            done(result)

    def keyPressEvent(self, event):
        if event.key() in (Qt.Key_Return, Qt.Key_Enter):
            self.decision.apply(bool(event.modifiers() & Qt.ShiftModifier))
        else:
            super().keyPressEvent(event)
