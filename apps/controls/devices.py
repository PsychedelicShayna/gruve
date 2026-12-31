"""The desktop's opt-in assistant controls and phone status."""
from importlib.util import find_spec
import json
import os
from pathlib import Path
import re
import socket
import subprocess
import time
import tomllib

from PySide6.QtCore import QTimer
from PySide6.QtNetwork import QLocalSocket
from PySide6.QtWidgets import QLineEdit

from .conversations import Conversations
from .theme import Button, GOLD, MINT, SKY, caption, label, line, note, panel, rule
from .ui import Page
from ...core.control import peer
from ...core.process import detach, refuse_in_test, testing

BIN = Path.home() / ".local/bin"
REGULAR = BIN / "gruve-converse"
TRIAL = BIN / "number-one-codex"
MODEL = BIN / "number-one-model"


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
                if isinstance(data.get("live"), dict):
                    info["live"] = data["live"]
                    info["starting_listener"] = not data.get("listener_ready") and not data.get("wake_paused")
                if data.get("assistant_names") is not None:
                    info["hands_free"] = dict(assistant=data["assistant_names"], dictate=data.get("dictation_name"),
                                              submit=data.get("voice_submit"), hush_key=data.get("hush_key"),
                                              contextual_replies=data.get("contextual_replies"))
                    if info[program].startswith("Say “"):
                        info[program] = "Ready for a wake phrase"
            else:
                info[program] = "On"
        except (OSError, ValueError, RuntimeError, subprocess.TimeoutExpired):
            info[program] = "Unknown"
    if os.access(TRIAL, os.X_OK):
        try:
            # The list is read from disk while the service is off. An older program has none.
            result = run_tool(TRIAL, "conversations", "--json")
            found = json.loads(result.stdout) if not result.returncode else None
            if isinstance(found, list):
                info["conversations"] = found
        except (OSError, ValueError, RuntimeError, subprocess.TimeoutExpired):
            pass
    return info


def converse(args):
    """Open, rename or begin a conversation. What the service answers is what the person reads."""
    reply = run_tool(TRIAL, *args, timeout=20)
    if reply.returncode:
        words = reply.stderr.strip().removeprefix("Error: ")
        raise RuntimeError(words or "Number One did not accept the request.")


def voice_routes(home, states):
    """Prefer the listener's active settings over the file for its next start."""
    settings = states.get("hands_free")
    if settings is None and states.get(TRIAL) == "Off":
        try:
            settings = tomllib.loads((home.root / "converse/codex.toml").read_text()).get("hands_free")
        except (OSError, ValueError):
            pass
    settings = settings if isinstance(settings, dict) else {}
    names = settings.get("assistant")
    if not isinstance(names, list) or not names or not all(isinstance(s, str) for s in names):
        names = ["Number One", "Computer"]
    name = "  /  ".join(s.title() for s in names)
    phrase = settings.get("dictate")
    recording = phrase.title() if isinstance(phrase, str) else ""
    signoff = "Say “over” to paste"
    if settings.get("submit"):
        signoff += " or “submit over” to paste and press Enter.\nAfter “over”, read silently and say “submit” next within 5 minutes"
    return name, recording, signoff, bool(settings.get("contextual_replies")), bool(settings.get("hush_key"))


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
    width_hint = 714
    height_hint = 900
    hint = "↵ Open    F2 Rename    Menu Sessions    Use in a trusted room"

    def __init__(self, shell):
        super().__init__(shell)
        self.body.setSpacing(9)
        self.working = False
        self.refreshing = False
        self.submitting = False
        self.placed = False
        self.controls = {}
        self.info = {}
        # The dedicated channel carries call state only. No recorder,
        # language model or subprocess polling while the page is open.
        self.live_feed = QLocalSocket(self)
        self.live_feed.connected.connect(lambda: self.live_feed.write(b'{"watch_live":true}\n'))
        self.live_feed.readyRead.connect(self.call_update)
        self.live_feed.disconnected.connect(self.call_disconnected)
        self.live_feed.errorOccurred.connect(self.call_disconnected)
        live = panel(self.body, gap=6)
        self.call_card = live.parentWidget()
        self.call_card.hide()
        self.call_phase = label("", 14, MINT, 500)
        self.call_name = label("", 20, MINT, 500, wrap=True)
        self.call_details = note()
        self.call_hint = note()
        self.start_call = Button("Start call", lambda: self.act(TRIAL, ["live","start"]), "primary")
        self.end_call = Button("End call", lambda: self.act(TRIAL, ["live","stop"]), "danger")
        self.mute_call = Button("Mute mic", self.toggle_microphone)
        self.end_call.setToolTip("Disconnect voice and keep the backend session and its jobs.")
        live.addLayout(line(caption("GPT Live"), None, self.call_phase))
        live.addLayout(line((self.call_name, 1), self.start_call, self.mute_call, self.end_call))
        live.addWidget(self.call_details)
        live.addWidget(self.call_hint)
        from .live import CallControls
        self.live_controls = CallControls(self,live)
        # Above the wake phrases: which conversation an order joins is read before how to give one.
        self.conversations = Conversations(self, self.change_conversation, self.open_terminal)
        self.body.addWidget(self.conversations)
        self.routes = panel(self.body, gap=6)
        self.address = label("", 20, MINT, 500, wrap=True)
        self.routes.addWidget(caption("Number One"))
        self.routes.addWidget(self.address)
        self.reply_hint = note()
        self.routes.addWidget(self.reply_hint)
        self.divider = rule()
        self.routes.addWidget(self.divider)
        self.recording_label = caption("Dictation")
        self.routes.addWidget(self.recording_label)
        self.recording = label("", 20, SKY, 500, wrap=True)
        self.routes.addWidget(self.recording)
        self.signoff = note()
        self.routes.addWidget(self.signoff)
        self.safety = note("", GOLD)
        for program, title in ((TRIAL, "NeoPi"), (REGULAR, "Regular")):
            body = panel(self.body)
            if program == REGULAR:
                self.regular_panel = body.parentWidget()
            status = note("Checking…", MINT)
            body.addLayout(line(caption(title), (status, 1), gap=18))
            actions = line()
            buttons = {}
            for name, args in (("Turn on", ["on"]), ("Start assistant", ["try"]), ("Check phrases · 15 s", ["check", "15"]),
                               ("Talk", ["talk"]), ("Hush", ["hush"]), ("Stop order", ["stop"]), ("Turn off", ["off"])):
                if (program == REGULAR and args[0] in ("try", "check", "hush")) or (program == TRIAL and args[0] == "on"):
                    continue
                control = Button(name, lambda p=program, a=args: self.act(p, a),
                                 "primary" if args[0] in ("on", "try", "talk") else "")
                actions.addWidget(control)
                control.setEnabled(False)
                buttons[args[0]] = control
            actions.addStretch()
            body.addLayout(actions)
            self.controls[program] = status, buttons
        self.body.addWidget(self.safety)
        self.typed = QLineEdit()
        self.typed.setPlaceholderText("Type an order for Number One…")
        self.typed.setAccessibleName("Order for Number One")
        self.send = Button("Send order", self.submit)
        self.send.setEnabled(False)
        self.body.addLayout(line((self.typed, 1), self.send))
        self.typed.returnPressed.connect(self.submit)
        self.model = Button("Number One model and reasoning…", self.choose_model)
        self.model.setToolTip("Change the running Number One trial or its next start")
        self.body.addLayout(line(Button("Refresh status", self.refresh, "link"), None, self.model))
        self.model.setVisible(os.access(MODEL, os.X_OK))
        self.refresh()

    def toggle_microphone(self):
        phase = self.info.get("live", {}).get("phase")
        self.act(TRIAL, ["live", "unmute" if phase == "muted" else "mute"])

    def call_update(self):
        while self.live_feed.canReadLine():
            try:
                state = json.loads(bytes(self.live_feed.readLine(16384)))["live"]
            except (ValueError, KeyError, TypeError):
                self.live_feed.abort()
                return
            if isinstance(state, dict):
                self.info["live"] = state
                self.show_call()

    def call_disconnected(self, *_):
        self.live_controls.transcript.listen(False)
        if not self.departed and not self.call_card.isHidden():
            self.call_phase.setText("Connection lost")
            self.call_card.setEnabled(False)

    def dispose(self):
        super().dispose()
        self.live_controls.transcript.listen(False)
        self.live_feed.abort()

    def show_call(self):
        call = self.info.get("live")
        self.live_controls.present(call or {})
        self.call_card.setVisible(bool(call))
        if not call:
            self.routes.parentWidget().show()
            return
        self.call_card.setEnabled(True)
        phase = call.get("phase")
        can_start = phase in ("ready", "failed")
        active = phase in ("listening", "speaking", "working", "muted")
        taking_audio = active or phase in ("connecting", "ending")
        self.call_name.setText(call["wake"])
        voice = call["voice"].capitalize()
        backend = call["backend"].split("/")[-1].replace("-", " ").title().replace("Gpt ", "GPT-")
        self.call_details.setText(f"Epsilon frontend   {voice}      ·      Epsilon backend   {backend}   ·   {call['thinking'].title()}")
        self.call_name.setToolTip(f"Say “{call['wake']}” on its own to begin.")
        self.call_details.setToolTip(f"{call['model']}   ·   {call['backend']}")
        text = {"ready":"Ready", "preparing":"Starting backend…", "connecting":"Connecting…",
                "ending":"Closing call…", "listening":"Listening", "working":"Working",
                "speaking":"Speaking", "muted":"Microphone muted", "failed":"Call failed",
                "offline":"Backend offline"}.get(phase,"Checking…")
        if can_start and call.get("backend_busy"):
            text = "Backend working · voice off"
        self.call_phase.setText(text)
        self.call_phase.setStyleSheet(f"background:transparent; color:{GOLD if phase in ('muted','failed','offline') else MINT}")
        if call.get("problem"):
            hint = call["problem"]
        elif phase == "connecting":
            hint = "Wait for the listening cue before speaking."
        elif phase == "ending":
            hint = "Returning the microphone to Number One and dictation…"
        elif taking_audio:
            hint = "Unmute to speak again." if phase == "muted" else "Talk naturally. Say goodbye to end the call."
            if self.info.get("hands_free", {}).get("hush_key"):
                hint += " Super+End hangs up immediately."
        else:
            hint = "Say the phrase and wait for the cue. OpenAI receives call audio. Jobs continue after you hang up."
        self.call_hint.setText(hint)
        self.start_call.setVisible(not taking_audio)
        self.start_call.setEnabled(can_start)
        self.end_call.setVisible(taking_audio)
        self.end_call.setEnabled(phase != "ending")
        self.mute_call.setVisible(active)
        self.mute_call.setText("Unmute mic" if phase == "muted" else "Mute mic")
        self.mute_call.setAccessibleName(self.mute_call.text())
        status, buttons = self.controls[TRIAL]
        self.routes.parentWidget().setVisible(not taking_audio)
        buttons["stop"].setText("Stop Number One order" if taking_audio else "Stop order")
        buttons["stop"].setAccessibleName(buttons["stop"].text())
        for name in ("off", "talk", "hush"):
            buttons[name].setVisible(not taking_audio and (name != "hush" or "hands_free" in self.info))
        status.setText("Number One and dictation wakes resume when you hang up." if taking_audio else
                       "Ready for a wake phrase" if self.info[TRIAL].startswith("GPT Live") else self.info[TRIAL])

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
        address, recording, signoff, contextual, key = voice_routes(self.home, states)
        self.address.setText(address)
        self.reply_hint.setText(
            "Reply while the listening light is on. Say “interrupt” and pause or keep talking. "
            "Use “steer” to change course or “queue” to follow the current turn." if contextual else
            "Wait for the listening cue, then give your order.")
        for item in (self.divider, self.recording_label, self.recording, self.signoff):
            item.setVisible(bool(recording))
        self.recording.setText(recording)
        self.signoff.setText("Wait for the cue, then dictate. " + signoff +
                             ".\nLeave 1½ seconds of quiet. Cancel with “Discard dictation. Confirm discard.”")
        voice = self.controls[TRIAL][1]["hush"]
        voice.setText("Hush · Super+End" if key else "Hush")
        voice.setToolTip("Silence the voice and listen. Background jobs keep running.")
        self.safety.setText("Voice commands can run as you. A wake phrase cannot verify who spoke." +
                            (" Luna checks recent conversation excerpts and spoken endings via OpenAI." if contextual else ""))
        self.regular_panel.setVisible(current != "Codex trial")
        for program, (status, buttons) in self.controls.items():
            status.setText(str(states[program]))
            off = states[program] == "Off"
            for action, button in buttons.items():
                start = action in ("on", "check", "try")
                button.setVisible(start == off)
                button.setEnabled(states[program] not in ("Unknown", "Unavailable") and
                                  not (action == "on" and current == "Codex trial"))
                if action == "hush":
                    button.setVisible(not off and "hands_free" in states)
        self.send.setEnabled(not self.submitting and current in ("Regular", "Codex trial"))
        self.conversations.present(states.get("conversations"), states[TRIAL] not in ("Off", "Unknown", "Unavailable"))
        if not self.placed and not self.conversations.isHidden():
            # Once, when the page opens: Down and Enter are then enough to change the conversation.
            self.placed = True
            self.conversations.rows.setFocus()
        self.show_call()
        if states.get("live") and not testing() and self.live_feed.state() == QLocalSocket.UnconnectedState:
            path = Path(os.environ["XDG_RUNTIME_DIR"]) / "gruve/profiles/codex/converse.sock"
            self.live_feed.connectToServer(str(path))
        if states.get("starting_listener") and states["live"].get("phase") in ("preparing", "ready") and not testing():
            # Startup can precede the local decoder. Check once after it has had time to load.
            if not getattr(self, "_checked_start", False):
                self._checked_start = True
                QTimer.singleShot(4000, self, self.refresh)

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
            if args[0] == "live" and self.live_feed.state() == QLocalSocket.ConnectedState:
                return
            if self.refreshing:
                QTimer.singleShot(8500, self, self.refresh)
            else:
                self.refresh()
        def accepted(_):
            if args[0] == "live":
                return
            if args[0] in ("check", "try", "on"):
                self.shell.notify("Starting the local wake check…" if args[0] == "check" else "Starting Number One…")
                for delay in (900, 3500, 8000, 19000):
                    QTimer.singleShot(delay, self, self.refresh)
            else:
                self.shell.notify("Request accepted")
        self.run(lambda: order(program, args), accepted, finally_=complete, change=f"Number One · {args[0]}")

    def change_conversation(self, args, said):
        """The service refuses in a plain sentence while something is under way. That sentence is shown."""
        if self.working:
            return
        self.working = True
        self.conversations.setEnabled(False)

        def complete():
            self.working = False
            self.conversations.setEnabled(True)
            self.conversations.rows.setFocus()
            self.refresh()
            # A change of session is finished by NeoPi a moment after the service accepted it.
            QTimer.singleShot(1500, self, self.refresh)

        self.run(lambda: converse(args), lambda _: self.shell.notify(said), finally_=complete,
                 change="Number One · conversation")

    def open_terminal(self, command):
        try:
            detach(command)
        except (OSError, RuntimeError) as exc:
            self.shell.warn(str(exc))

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
