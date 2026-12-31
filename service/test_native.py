"""Exercise the voice tools against a disposable GRUVE profile and controller."""

import hashlib
import os
import tempfile
from pathlib import Path
import unittest
from unittest.mock import patch

from . import native, selection, settings, choices
from .pipeline import Home


class VoiceActions(unittest.TestCase):
    def setUp(self):
        self.base = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.home = Home(self.base / "profile")
        self.home.ensure()
        self.home.select_input("ctrl-v")
        self.state = self.base / "state/selection.json"
        self.runtime = self.base / "runtime"
        self.enterContext(patch.object(native, "voice", return_value={"status": {"live": None}}))
        self.enterContext(patch.object(settings, "ask", side_effect=self.recorder))
        self.engine = "segments-assemblyai"

    def recorder(self, runtime, request, service, **options):
        if service != "GRUVE recorder":
            raise ConnectionRefusedError("Not running.")
        self.assertEqual(runtime, self.runtime)
        if request["command"] == "engines":
            return {"engines": ["segments-assemblyai", "segments-soniox"], "engine": self.engine}
        if request["command"] == "configure":
            selection.configure(request["name"], self.home.root, request).commit(lambda *_: None)
        if request["command"] == "engine":
            self.engine = request["name"]
        if request["command"] == "apply-pipeline":
            choices.apply(self.home, request)
            return {"applied": "next", "reason": "Saved."}
        return {
            "engine": self.engine,
            "state": "idle",
            "private_text": "Not for an inventory",
            "queue": [{"result": "Private transcript."}],
        }

    def call(self, action, **params):
        return native.dispatch(dict(action=action, **params), self.home, self.runtime, self.state)

    def test_public_inventory_and_persistence(self):
        inventory = self.call("settings")
        self.assertNotIn("private", str(inventory).lower())
        self.assertIn("ctrl-v", inventory["settings"]["delivery"]["allowed"])
        self.assertIn("segments-assemblyai", inventory["settings"]["engine"]["allowed"])
        self.assertEqual(self.call("set", key="soft", value=8)["segments"]["soft"], 8)
        self.assertEqual(self.call("set", key="max_seconds", value=210)["capture"]["max_seconds"], 210)
        self.assertEqual(self.call("set", key="threshold", value=71)["capture"]["threshold"], 71)
        self.assertEqual(self.call("set", key="detector", value="off")["segments"]["soft"], 8)
        with self.assertRaises(ValueError):
            self.call("set", key="threshold", value=150)
        self.assertEqual(self.call("status")["capture"]["threshold"], 71)
        self.assertEqual(self.call("set", key="engine", value="segments-soniox")["engine"], "segments-soniox")

    def test_retention_marker_and_routes(self):
        for key in ("show_words", "hide_last_preview", "history"):
            for v in (True, False):
                self.assertEqual(self.call("set", key=key, value=v)[key], v)
        with self.assertRaises(ValueError):
            self.call("set", key="show_words", value="no")
        result = self.call("set", key="delivery", value="ctrl-shift-v")
        self.assertEqual(result["delivery"], "ctrl-shift-v")
        self.assertEqual(result["applied"], "next")
        with self.assertRaises(ValueError):
            self.call("set", key="post_processor", value="../custom")
        with self.assertRaises(ValueError):
            self.call("set", key="API_KEY", value="something")

    def test_monitor_names_are_explicit(self):
        outputs = [dict(name="DP-1", primary=True), dict(name="HDMI-0", primary=False)]
        self.assertEqual(native.display_name("primary", outputs), "primary")
        self.assertEqual(native.display_name("Secondary", outputs), "HDMI-0")
        self.assertEqual(native.display_name("dp-1", outputs), "DP-1")
        with self.assertRaises(ValueError):
            native.display_name("secondary", outputs[:1])
        with self.assertRaises(ValueError):
            native.display_name("DP-1; echo huh", outputs)
        with patch.object(native, "monitors", return_value=outputs), patch.object(native, "live") as runner:
            self.call("move_overlay", monitor="secondary")
            runner.assert_called_once_with("display", monitor="HDMI-0")
            self.call("preview", enabled=False)
            runner.assert_called_with("display", preview=False)

    def test_the_frontend_is_muted_apart_from_the_microphone(self):
        with patch.object(native, "voice", return_value={"result": {"speech_muted": True}}) as voice:
            self.assertEqual(self.call("speech", muted=True), {"speech_muted": True})
            voice.assert_called_once_with({"live_control": {"action": "speech", "muted": True}})
            with self.assertRaises(ValueError):
                self.call("speech")
        call = {"phase": "listening", "speech_muted": True}
        with patch.object(native, "voice", return_value={"status": {"live": call}}):
            self.assertEqual(self.call("status")["live"], call)

    def test_an_assistant_changes_the_conversation_only_after_its_turn(self):
        row = {"id": 2, "title": "Tax form", "open": False, "began": "2026-12-28T02:15:33Z",
               "number_one": {"id": "one", "file": "/private/one.jsonl", "resume": "npi-nightly --resume …"}}
        with patch.object(native, "voice", return_value={"conversations": [row]}) as voice:
            listed = self.call("conversation_list")["conversations"]
            voice.assert_called_once_with({"conversations": True})
        self.assertEqual(listed, [{"id": 2, "title": "Tax form", "open": False, "began": "2026-12-28T02:15:33Z",
                                   "last_used": None, "number_one": "one", "epsilon": None}])
        with patch.object(native, "voice", return_value={"result": {"waits": True, "text": "It opens later."}}) as voice:
            self.assertEqual(self.call("conversation_open", which="tax form")["text"], "It opens later.")
            voice.assert_called_with({"conversation": {"action": "open", "which": "tax form", "after_turn": True}})
            self.call("conversation_new")
            voice.assert_called_with({"conversation": {"action": "new", "after_turn": True}})
            self.call("conversation_rename", which=2, title="Taxes")
            voice.assert_called_with({"conversation": {"action": "rename", "which": "2", "title": "Taxes"}})
            self.call("conversation_stay")
            voice.assert_called_with({"conversation": {"action": "stay"}})
            for action in ("conversation_open", "conversation_rename", "conversation_delete"):
                with self.assertRaises(ValueError):
                    self.call(action)

    def test_export_is_an_exact_file_not_a_rendering(self):
        text = "  <realtime_delegation>\r\n  <input>Grüße  &amp;  42</input>\n\t</realtime_delegation>\n"
        raw = text.encode()
        record = dict(
            id=1,
            kind="Debug data",
            bytes=len(raw),
            payload=text,
            sha256=hashlib.sha256(raw).hexdigest(),
            matches_provider_input=True,
        )
        out = native.save_payload(record, self.base / "debug")
        p = Path(out["path"])
        self.assertEqual(p.stat().st_mode & 0o777, 0o600)
        self.assertEqual(p.read_bytes(), raw)
        with self.assertRaises(RuntimeError):
            native.save_payload(record | {"payload": text.strip()}, self.base / "debug")
        with self.assertRaises(ValueError):
            native.save_payload({}, self.base / "debug")

    def test_canvas_title_check_before_opening_existing_service(self):
        with patch.object(native, "HTTPConnection") as http, patch.object(native, "detach") as launch:
            page = http.return_value.getresponse.return_value
            page.status = 200
            page.read.return_value = b"<title>unrelated service</title>"
            with self.assertRaises(RuntimeError):
                native.canvas(10205)
            launch.assert_not_called()
            page.read.return_value = b"<title>GRUVE Canvas</title>"
            self.assertEqual(native.canvas(10205)["canvas"], "already running")
            launch.assert_called_once_with(["xdg-open", "http://127.0.0.1:10205/"])
