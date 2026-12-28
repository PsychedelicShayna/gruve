"""An imitation recorder for launcher tests. It uses the real review, consent and hot-swap rules."""
from ...service import choices
from ...service.pipeline import Execution


class Recorder:
    """Answers `apply-pipeline` like the service, without audio, sockets or running a step."""

    def __init__(self, session, later=None):
        self.session, self.home = session, session.home
        self.take, self.state, self.ident = None, "idle", 0
        self.sent, self.later = [], later
        self.before = lambda: None  # Runs just before a request is decided, like a step that starts then.
        session.data = dict(state="idle", engine="segments-soniox", queue=[], recording_plan=None,
                            unsent=[], history_enabled=True)
        session.command = self.command

    def record(self, begun=0):
        self.take, self.state, self.ident = Execution(self.home.resolve()), "recording", self.ident + 1
        self.advance(begun)

    def advance(self, begun, state=None, delivering=False):
        self.take.begun, self.take.delivering = begun, delivering
        self.state = state or ("delivering" if begun else "recording")
        self.publish()

    def finish(self):
        self.take, self.state = None, "idle"
        self.publish()

    def row(self):
        if self.take:
            return dict(id=self.ident, started=1000.5 + self.ident, engine="segments-soniox", state=self.state,
                        pipeline="idle", started_preset=self.take.original.preset, begun=self.take.begun,
                        delivering=self.take.delivering, can_insert=False, can_hold=False, history_only=False,
                        **choices.describe(self.take.plan))

    def publish(self):
        row = self.row()
        self.session.data = dict(self.session.data, state=self.state, recording_plan=row, queue=[row] if row else [])
        self.session.changed.emit(self.session.data)

    def answer(self, message):
        self.before()
        plan, row = choices.apply(self.home, message), self.row()
        if not message["current"]:
            reason = "For the next recording."
        elif not row or message["current"] != {key: row[key] for key in ("id", "started")}:
            reason = "That recording is no longer in front."
        else:
            reason = self.take.reason(plan)
        switched = not reason
        if switched:
            reason = f"Switch from step {self.take.begun + 1}." if self.take.begun else "This recording can still switch."
            if not message["preview"]:
                self.take.plan = plan
        return dict(applied="current" if switched else "next", reason=reason, recording_plan=self.row(),
                    next_pipeline=choices.describe(plan))

    def command(self, message, done=None, *, failed=None, finally_=None, **kwargs):
        self.sent.append(message)

        def decide():
            try:
                result = self.answer(message)
            except (OSError, RuntimeError, ValueError) as error:
                (failed or self.session.warning.emit)(str(error))
            else:
                if done:
                    done(result)
                if not message["preview"]:
                    self.publish()
            finally:
                if finally_:
                    finally_()

        if self.later is None:
            decide()
        else:
            self.later.append(decide)

    @property
    def applied(self):
        return [message for message in self.sent if not message["preview"]]
