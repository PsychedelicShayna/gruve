"""The desktop's opt-in assistant controls and phone status."""
from importlib.util import find_spec
import json
import os
from pathlib import Path
import re
import socket
import subprocess
import time

from PySide6.QtCore import QTimer
from PySide6.QtWidgets import QLineEdit

from .theme import Button, GOLD, MINT, caption, label, line, note, panel
from .ui import Page
from ...core.control import peer
from ...core.process import detach, refuse_in_test, testing

BIN = Path.home() / ".local/bin"
REGULAR = BIN / "gruve-converse"
TRIAL = BIN / "number-one-codex"
MODEL = BIN / "number-one-model"
SOUNDS = "gruve-sound-follow.service"


def run_tool(*args, timeout=4):
    refuse_in_test(*args)
    if testing():
        raise RuntimeError("Desktop services are disabled in tests")
    return subprocess.run(list(args), text=True, capture_output=True, stdin=subprocess.DEVNULL, timeout=timeout)


def assistant_state():
    """A status request never opens the microphone or starts either service."""
    info = {}
    for program in (TRIAL, REGULAR):
        if not os.access(program, os.X_OK):
            info[program] = "Unavailable"
            continue
        try:
            result = run_tool(program, "status", *(["--json"] if program == TRIAL else []))
            if result.returncode:
                info[program] = "Off"
            elif program == TRIAL:
                data = json.loads(result.stdout)
                info[program] = data.get("listening") or "On"
            else:
                info[program] = "On"
        except (OSError, ValueError, RuntimeError, subprocess.TimeoutExpired):
            info[program] = "Unknown"
    return info


def assistant_name(info):
    if info.get(TRIAL) not in (None, "Off", "Unavailable", "Unknown"):
        return "Codex trial"
    if info.get(REGULAR) == "On":
        return "Regular"
    if "Unknown" in info.values():
        return "Unknown"
    return "Off" if "Off" in info.values() else "Unavailable"


def phone_status():
    try:
        report = run_tool("journalctl", "--user", "-u", "voiceportald.service", "-n", "1",
                          "-o", "json", "--no-pager")
        entry = json.loads(report.stdout)
        age = time.time() - int(entry["__REALTIME_TIMESTAMP"]) / 1e6
        stats = dict(re.findall(r"(\w+)=(\d+)", entry["MESSAGE"]))
        if age > 45 or not int(stats.get("frames", 0)):
            return "No recent audio"
        return "Two senders" if int(stats.get("rejected", 0)) > 100 else "Sending audio"
    except (OSError, ValueError, TypeError, KeyError, RuntimeError, subprocess.TimeoutExpired):
        return "Unknown"


def submit_event(path, text):
    """Return the conversation event number. Never follow a long-running order or retry."""
    payload = json.dumps({"event": {"type": "typed", "text": text}}).encode() + b"\n"
    with socket.socket(socket.AF_UNIX) as connection:
        connection.settimeout(3)
        connection.connect(str(path))
        if peer(connection)[1] != os.getuid():
            raise RuntimeError("The assistant belongs to a different user.")
        try:
            connection.sendall(payload)
            with connection.makefile("rb") as stream:
                reply = json.loads(stream.readline(65536))
            if isinstance(reply, dict):
                if reply.get("error"):
                    raise RuntimeError(f"Order declined. {reply['error']}")
                if type(reply.get("seq")) is int and reply["seq"] >= 0:
                    return reply["seq"]
        except (OSError, ValueError):
            pass
    raise RuntimeError("No receipt. The order may be running. Check Number One before sending again.")


def order(program, args):
    if testing():
        raise RuntimeError("Assistant actions are disabled in tests")
    if args[0] == "say":
        runtime = Path(os.environ["XDG_RUNTIME_DIR"]) / "gruve"
        if program == TRIAL:
            runtime = runtime / "profiles/codex"
        return submit_event(runtime / "converse.sock", args[1])
    if args == ["on"] and find_spec("gruve.apps.number_one"):
        from ..number_one import turn_on
        turn_on()
        return
    if args[0] == "check":
        detach(["alacritty", "--title", "Number One · Local wake check", "-e", "sh", "-c",
                '"$1" check 15; printf "\\nPress Enter to close. "; read -r _', "sh", str(program)])
        return
    if args[0] in ("try", "on"):
        detach([str(program), *args])
        return
    reply = run_tool(program, *args, timeout=20)
    if reply.returncode:
        raise RuntimeError(reply.stderr.strip() or "Number One did not accept the request.")


class Assistant(Page):
    title = "Number One"
    height_hint = 755
    hint = "Wake checks run locally and cannot carry out orders. The trial restores the idle regular assistant."

    def __init__(self, shell):
        super().__init__(shell)
        self.working = False
        self.refreshing = False
        self.submitting = False
        self.controls = {}
        self.info = {}
        self.body.addWidget(label("Voice control", 21, weight=500))
        self.body.addWidget(note("In a trusted room, say “Number One” or “Computer” and give an order. "
                                 "The trial listens locally for those names and pauses during dictation."))
        self.body.addWidget(note("A running assistant can execute commands as you without asking again. "
                                 "A wake name does not verify who spoke.", GOLD))
        self.body.addWidget(note("Both profiles use a [converse] section in GRUVE settings. "
                                 "The scout model helps Number One look things up."))
        for program, title in ((REGULAR, "Regular"), (TRIAL, "Codex trial")):
            body = panel(self.body)
            status = note("Checking…", MINT)
            body.addLayout(line(caption(title), (status, 1), gap=18))
            body.addWidget(note("config.toml   ·   Wake words are optional."
                                if program == REGULAR else
                                "converse/codex.toml   ·   Temporarily pauses the idle regular assistant."))
            actions = line()
            buttons = {}
            for name, args in (("Turn on", ["on"]), ("Start trial", ["try"]), ("Test names · 15 s", ["check", "15"]),
                               ("Talk", ["talk"]), ("Stop order", ["stop"]), ("Turn off", ["off"])):
                if (program == REGULAR and args[0] in ("try", "check")) or (program == TRIAL and args[0] == "on"):
                    continue
                control = Button(name, lambda p=program, a=args: self.act(p, a),
                                 "primary" if args[0] in ("on", "try", "talk") else "")
                actions.addWidget(control)
                control.setEnabled(False)
                buttons[args[0]] = control
            actions.addStretch()
            body.addLayout(actions)
            self.controls[program] = status, buttons
        self.typed = QLineEdit()
        self.typed.setPlaceholderText("Type an order for the active assistant…")
        self.typed.setAccessibleName("Order for Number One")
        self.send = Button("Send order", self.submit)
        self.send.setEnabled(False)
        self.body.addLayout(line((self.typed, 1), self.send))
        self.typed.returnPressed.connect(self.submit)
        self.model = Button("Model and reasoning…", self.choose_model)
        self.model.setToolTip("Change the running Number One trial or its next start")
        self.body.addLayout(line(Button("Refresh status", self.refresh, "link"), None, self.model))
        self.model.setVisible(os.access(MODEL, os.X_OK))
        self.refresh()

    def choose_model(self):
        try:
            detach([str(MODEL)])
        except (OSError, RuntimeError) as exc:
            self.shell.warn(str(exc))

    def refresh(self):
        if not self.working and not self.refreshing:
            self.refreshing = True
            self.run(assistant_state, self.loaded, finally_=self.finished)

    def finished(self):
        self.refreshing = False

    def loaded(self, states):
        if self.working:
            return
        self.info = states
        current = assistant_name(states)
        for program, (status, buttons) in self.controls.items():
            status.setText(str(states[program]))
            off = states[program] == "Off"
            for action, button in buttons.items():
                start = action in ("on", "check", "try")
                button.setVisible(start == off)
                button.setEnabled(states[program] not in ("Unknown", "Unavailable") and
                                  not (action == "on" and current == "Codex trial"))
        self.send.setEnabled(not self.submitting and current in ("Regular", "Codex trial"))

    def act(self, program, args):
        if self.working:
            return
        if args[0] in ("try", "on") and not self.confirm("Start Number One?",
                "It can hear orders and run commands without confirmation. Only start it in a trusted room."):
            return
        self.working = True
        self.inner.setEnabled(False)
        def complete():
            self.working = False
            self.inner.setEnabled(True)
            if self.refreshing:
                QTimer.singleShot(8500, self, self.refresh)
            else:
                self.refresh()
        def accepted(_):
            if args[0] in ("check", "try", "on"):
                self.shell.notify("Starting the local wake check…" if args[0] == "check" else "Starting Number One…")
                for delay in (900, 3500, 8000, 19000):
                    QTimer.singleShot(delay, self, self.refresh)
            else:
                self.shell.notify("Request accepted")
        self.run(lambda: order(program, args), accepted, finally_=complete, change=f"Number One · {args[0]}")

    def submit(self):
        if self.typed.text().strip() and self.send.isEnabled():
            program = TRIAL if assistant_name(self.info) == "Codex trial" else REGULAR
            text = self.typed.text()
            self.submitting = True
            self.send.setEnabled(False)
            self.typed.clear()
            self.typed.setReadOnly(True)
            self.shell.notify("Sending order…")

            def complete():
                self.submitting = False
                self.typed.setReadOnly(False)
                self.send.setEnabled(assistant_name(self.info) in ("Regular", "Codex trial"))

            def failed(message):
                if not message.startswith("No receipt"):
                    self.typed.setText(text)
                self.shell.warn(message)

            self.run(lambda: order(program, ["say", text]),
                     lambda seq: self.shell.notify(f"Number One accepted order #{seq}"),
                     failed=failed, finally_=complete)

    def can_leave(self):
        if self.submitting:
            self.shell.notify("Waiting for the order receipt…")
            return False
        return True


class Phone(Page):
    title = "Phone microphone"
    height_hint = 405
    hint = "Pairing opens a private, short-lived code in a terminal."

    def __init__(self, shell):
        super().__init__(shell)
        body = panel(self.body)
        body.addWidget(caption("Receiver"))
        self.status = label("Checking…", 20, MINT)
        body.addWidget(self.status)
        body.addWidget(note("Choose the phone source in your desktop’s sound settings. "
                            "If two phones are sending audio, disconnect one first."))
        body.addLayout(line(Button("Refresh", self.refresh), None, Button("Pair a phone", self.pair, "primary")))
        self.refresh()

    def refresh(self):
        self.run(phone_status, self.status.setText)

    def pair(self):
        program = str(Path(__file__).resolve().parents[2] / "service/bin/gruve")
        command = ["alacritty", "--title", "Pair a phone", "-e", "sh", "-c",
                   '"$1" pair; printf "\\nPress Enter to close. "; read -r _', "sh", program]
        self.run(lambda: detach(command), lambda _: self.shell.close())
