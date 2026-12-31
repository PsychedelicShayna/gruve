"""Change real settings files through stand-ins that listen on real sockets, in a disposable profile."""

import json
import os
from pathlib import Path
import socketserver
import tempfile
import threading
import unittest
from unittest.mock import patch

from . import choices, native, selection, settings
from .pipeline import Home
from ..core.engines import engine_names
from ..core.paths import SPEECH, runtime_folder
from ..core.signin import keys
from ..shape.filters import chain
from ..speak.dispatch.voice_card import validate_tweaks

ASSEMBLY, SONIOX = "segments-assemblyai", "streaming/soniox/stt-rt-v6"
SECRET, WORDS = "synthetic-key-7391", "Private transcript"
VOICES = [
    dict(id="local:bm_fable", name="Local Kokoro · bm_fable · British", defaults=dict(speed=1.0, initial_silence=7)),
    dict(id="local:phonon-31m", name="Local Phonon 31M", defaults=dict(speed=1.0, initial_silence=0)),
]


class Service:
    """Answers one JSON line per connection, like the recorder and the speech dispatcher."""

    def __init__(self, folder, answer):
        self.received = []

        class Handler(socketserver.StreamRequestHandler):
            def handle(handler):
                message = json.loads(handler.rfile.readline())
                self.received.append(message)
                try:
                    reply = dict(ok=True, result=answer(message))
                except Exception as error:
                    reply = dict(ok=False, error=str(error))
                handler.wfile.write(json.dumps(reply).encode() + b"\n")

        folder.mkdir(parents=True, exist_ok=True)
        self.server = socketserver.UnixStreamServer(str(folder / "control.sock"), Handler)
        self.path = folder / "control.sock"
        self.thread = threading.Thread(target=self.server.serve_forever, kwargs=dict(poll_interval=0.01))
        self.thread.start()

    def sent(self, *commands):
        return [message for message in self.received if message["command"] in commands]

    def stop(self):
        if self.path.exists():
            self.server.shutdown()
            self.thread.join()
            self.server.server_close()
            self.path.unlink()


class Settings(unittest.TestCase):
    def setUp(self):
        base = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.enterContext(patch.dict(os.environ, {
            "XDG_CONFIG_HOME": str(base), "XDG_STATE_HOME": str(base / "state"), "XDG_CACHE_HOME": str(base / "cache"),
            "XDG_RUNTIME_DIR": str(base / "run")}))
        self.home = Home(base / "gruve")
        self.home.ensure()
        self.home.select_input("ctrl-v")
        self.state = base / "state/selection.json"
        self.runtime = base / "run/recorder"
        self.engine, self.refuse = ASSEMBLY, {}
        self.voice, self.tweaks = "local:bm_fable", {}
        self.sound = False
        self.recorder = Service(self.runtime, self.record)
        self.addCleanup(self.recorder.stop)
        self.speech = Service(runtime_folder(SPEECH), self.speak)
        self.addCleanup(self.speech.stop)
        self.enterContext(patch("gruve.speak.dispatch.__main__.local_voices", return_value=VOICES))
        self.enterContext(patch.object(settings, "sounds", side_effect=self.sounds))
        keys.set_key("soniox", SECRET)

    def sounds(self, enabled=None):
        if enabled is not None:
            self.sound = enabled
        return self.sound

    def record(self, message):
        command = message["command"]
        if error := self.refuse.get(command):
            raise ValueError(error)
        if command == "engines":
            return dict(engines=engine_names(()), engine=self.engine)
        if command == "configure":
            selection.configure(message["name"], self.home.root, message).commit(lambda *_: None)
        if command in ("engine", "configure"):
            self.engine = message["name"]
        if command == "apply-pipeline":
            choices.apply(self.home, message)
            return dict(applied="next", reason="For the next recording.")
        if command == "set-history":
            native.History(self.state).set_enabled(self.home, message["enabled"])
        return dict(engine=self.engine, state="idle", pipeline="idle", recording_plan=None,
                    history_enabled=native.History(self.state).enabled(), queue=[dict(result=WORDS)], error=WORDS)

    def speak(self, message):
        if message["command"] == "choose":
            self.voice = message["choice"]
            if "tweaks" in message:
                self.tweaks[self.voice] = validate_tweaks(message["tweaks"])
        return dict(choice=self.voice, tweaks=self.tweaks, error=WORDS)

    def call(self, action, **data):
        reply = native.dispatch(dict(action=action, **data), self.home, self.runtime, self.state)
        for private in (SECRET, WORDS):
            self.assertNotIn(private, json.dumps(reply))
        return reply

    def set(self, **changes):
        return self.call("set", changes=changes)

    def add(self, name, *stages):
        """A saved step list."""
        (self.home.presets / name).mkdir()
        chain.save(self.home, name, chain.load(self.home, name)["revision"], list(stages))

    def snapshot(self):
        files = {str(p): p.read_bytes() for p in self.home.root.rglob("*") if p.is_file()}
        return files, self.home.preset(), self.home.input_method(), self.engine, self.voice, self.tweaks, self.sound

    def test_provider_and_mode_change_as_one_engine(self):
        reply = self.set(provider="Soniox", mode="streaming")
        self.assertEqual([m["name"] for m in self.recorder.sent("engine", "configure")], [SONIOX])
        self.assertEqual((reply["provider"], reply["mode"], reply["model"], reply["engine"]),
                         ("soniox", "Streaming", "stt-rt-v6", SONIOX))
        self.assertEqual(reply["changed"], ["provider", "mode"])
        self.assertNotIn("failed", reply)

    def test_audio_values_go_to_the_new_engine_in_the_same_request(self):
        reply = self.set(provider="soniox", hard=20, soft=12, threshold=40)
        sent, = self.recorder.sent("engine", "configure")
        self.assertEqual((sent["command"], sent["name"]), ("configure", "segments-soniox"))
        self.assertEqual((reply["segments"]["soft"], reply["segments"]["hard"], reply["capture"]["threshold"]), (12, 20, 40))
        self.assertEqual(settings.audio(ASSEMBLY, self.home.root).soft, 6)

    def test_choosing_an_engine_keeps_what_the_new_provider_has(self):
        names = engine_names(["mine"])
        for current, wanted, expected in (
                (ASSEMBLY, dict(provider="soniox"), "segments-soniox"),
                ("openai/whisper-1", dict(mode="streaming"), "streaming/openai/whisper-1"),
                (ASSEMBLY, dict(mode="Streaming"), "streaming/assemblyai/assemblyai-stt-3-7-realtime"),
                (ASSEMBLY, dict(model="Universal 2"), "segmented/assemblyai/universal-2"),
                (ASSEMBLY, dict(model="GPT Transcribe"), "segmented/openai/gpt-transcribe"),
                (SONIOX, dict(model="stt-async-v5", mode="after_stop"), "soniox/stt-async-v5"),
                (SONIOX, dict(provider="listener"), "parakeet"),
                (SONIOX, dict(provider="Grok"), "streaming/xai/grok-voice-transcribe-2.0"),
                (SONIOX, dict(provider="custom"), "mine"),
                ("gone", dict(provider="soniox"), "soniox")):
            with self.subTest(current=current, wanted=wanted):
                self.assertEqual(settings.resolve_engine(wanted, names, current), expected)

    def test_an_impossible_choice_names_the_possible_ones(self):
        for wanted, expected in (
                (dict(provider="listener", mode="Streaming"), "Buffered phrases, Each phrase.*soniox, assemblyai"),
                (dict(provider="deepgram"), r"soniox.*xai \(Grok\)"),
                (dict(mode="live"), "After stop, .*Streaming"),
                (dict(provider="soniox", model="whisper-1"), "stt-async-v6"),
                (dict(provider="soniox", engine=ASSEMBLY), "Not both"),
                (dict(provider=7), "soniox")):
            before = self.snapshot()
            with self.subTest(wanted=wanted), self.assertRaisesRegex(ValueError, expected):
                self.set(**wanted)
            self.assertEqual(self.snapshot(), before)

    def test_one_bad_value_changes_nothing(self):
        good = dict(provider="soniox", history=False, show_words=True, dictation_sounds=True, delivery="type",
                    read_aloud_speed=1.2)
        before = self.snapshot()
        for bad in (dict(hide_last_preview="no"), dict(threshold=150), dict(read_aloud_initial_silence=400),
                    dict(post_processor="missing"), dict(api_keys="x"), dict(SECRET=1), dict(mode="Each phrase")):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                self.set(**good | bad)
            self.assertEqual(self.snapshot(), before)
        self.assertFalse(self.recorder.sent("engine", "configure", "apply-pipeline", "set-history"))
        self.assertFalse(self.speech.sent("choose"))

    def test_every_setting_can_change_in_one_call(self):
        self.add("Tidy up", dict(type="trim"))
        wanted = dict(provider="soniox", max_seconds=None, detector="earshot", floor_db=-50, history=False,
                      post_processor="tidy-up", delivery="type", read_aloud_voice="Fable", read_aloud_speed=1.25,
                      dictation_sounds=True, retry_paused=True, show_words=True, hide_last_preview=True)
        reply = self.set(**wanted)
        self.assertEqual(set(reply["changed"]), set(wanted))
        self.assertEqual({name: reply[name] for name in ("post_processor", "delivery", "read_aloud_voice")},
                         dict(post_processor="Tidy up", delivery="type", read_aloud_voice="local:bm_fable"))
        self.assertEqual((reply["post_processor_kind"], reply["live_editing"]), ("steps", dict(mode="off")))
        for name in ("history", "read_aloud_speed", "dictation_sounds", "retry_paused", "show_words", "hide_last_preview"):
            self.assertEqual(reply[name], wanted[name])
        self.assertEqual(reply["applied"], "next")

    def test_a_later_failure_is_reported_with_what_was_done(self):
        self.refuse["apply-pipeline"] = "The pipeline is busy."
        reply = self.set(show_words=True, delivery="type", provider="soniox", dictation_sounds=True)
        self.assertEqual(reply["changed"], ["provider"])
        self.assertEqual(reply["failed"], dict(settings=["delivery"], error="The pipeline is busy."))
        self.assertEqual(reply["not_changed"], ["dictation_sounds", "show_words"])
        self.assertEqual((reply["provider"], reply["delivery"], reply["show_words"], reply["dictation_sounds"]),
                         ("soniox", "ctrl-v", False, False))
        with self.assertRaisesRegex(RuntimeError, "busy"):
            self.call("set", key="delivery", value="type")

    def test_an_unconfirmed_engine_is_a_failure(self):
        self.recorder.stop()
        self.recorder = Service(self.runtime, lambda message: dict(engines=engine_names(()), engine=ASSEMBLY))
        self.addCleanup(self.recorder.stop)
        reply = self.set(provider="soniox")
        self.assertIn("did not confirm", reply["failed"]["error"])
        self.assertEqual((reply["changed"], reply["provider"]), ([], "assemblyai"))

    def test_the_old_form_and_its_nulls(self):
        self.assertTrue(self.call("set", key="show_words", value=True, changes=None)["show_words"])
        self.assertTrue(self.call("set", changes=dict(hide_last_preview=True), key=None, value=None)["hide_last_preview"])
        for data in (dict(changes=dict(show_words=False), key="history", value=True), dict(changes={}), dict(changes=[]),
                     dict(key="history"), {}):
            with self.subTest(data=data), self.assertRaises(ValueError):
                self.call("set", **data)
        self.assertTrue(self.call("status")["show_words"])

    def test_listed_ranges_are_the_ones_that_are_enforced(self):
        listed = self.call("settings")["settings"]
        self.assertEqual(set(listed), set(settings.SETTINGS))
        for name in (*settings.CAPTURE, *settings.CUTS):
            allowed = listed[name]["allowed"]
            if name == "detector":
                continue
            for value, fits in ((allowed["from"], True), (allowed["to"], True),
                                (allowed["from"] - 1, False), (allowed["to"] + 1, False)):
                wanted = {name: value} | (dict(hard=30) if name == "soft" else dict(soft=1) if name == "hard" else {})
                with self.subTest(name=name, value=value):
                    if fits:
                        self.assertNotIn("failed", self.set(**wanted))
                    else:
                        self.assertRaises(ValueError, self.set, **wanted)
            if "null" in allowed:
                self.assertNotIn("failed", self.set(**{name: None}))

    def test_inventory_lists_choices_and_only_the_status_of_keys(self):
        listed = self.call("settings")["settings"]
        self.assertEqual(listed["provider"]["value"], "assemblyai")
        soniox = listed["provider"]["allowed"]["soniox"]
        self.assertEqual(soniox["modes"]["Streaming"]["stt-rt-v6"], "Soniox v6")
        self.assertIn("retires", soniox["modes"]["Streaming"]["stt-rt-v5"])
        self.assertEqual(listed["mode"]["allowed"], ["After stop", "Segmented", "Streaming"])
        self.assertIn("local:phonon-31m", listed["read_aloud_voice"]["allowed"])
        self.assertEqual(listed["api_keys"]["value"]["soniox"], "stored")
        self.assertEqual(listed["api_keys"]["value"]["assemblyai"], "not set")
        self.set(mode="streaming")
        self.assertIn("Segmented", self.call("settings")["settings"]["soft"]["unavailable"])
        with self.assertRaisesRegex(ValueError, "uninterrupted"):
            self.set(detector="silero")

    def test_read_aloud_tweaks_belong_to_a_voice(self):
        self.set(read_aloud_speed=1.5, read_aloud_initial_silence=3)
        self.assertEqual(self.tweaks["local:bm_fable"], dict(speed=1.5, initial_silence=3))
        self.assertIsNone(self.set(read_aloud_speed=None)["read_aloud_speed"])
        self.assertEqual(self.tweaks["local:bm_fable"], dict(initial_silence=3))
        with self.assertRaisesRegex(ValueError, "xAI"):
            self.set(read_aloud_voice="altair", read_aloud_speed=1.1)
        self.assertEqual(self.set(read_aloud_voice="altair")["read_aloud_voice"], "xai:altair")

    def test_sending_words_to_openai_needs_approval_once(self):
        self.add("Luna", dict(type="luna", mode="apply", repairs=False, context=False))
        before = self.snapshot()
        with self.assertRaisesRegex(ValueError, "allow_luna.*OpenAI"):
            self.set(post_processor="Luna", show_words=True)
        self.assertEqual(self.snapshot(), before)
        reply = self.call("set", changes=dict(post_processor="Luna"), allow_luna=True)
        self.assertEqual(reply["live_editing"], dict(mode="apply", repairs=False, context=False))
        self.assertEqual(self.set(delivery="type")["delivery"], "type")
        self.assertIs(self.home.check_luna("Luna", self.home.stages()[0]), False)

    def test_absent_services_leave_the_rest_usable(self):
        self.recorder.stop()
        self.speech.stop()
        reply = self.set(show_words=True, delivery="type", history=False)
        self.assertEqual((reply["state"], reply["delivery"], reply["show_words"], reply["history"]),
                         ("offline", "type", True, False))
        self.assertIn("not running", reply["unavailable"]["provider"])
        self.assertIn("not running", reply["unavailable"]["read_aloud_voice"])
        with self.assertRaisesRegex(OSError, "not running"):
            self.set(provider="soniox", show_words=False)
        self.assertTrue(self.call("status")["show_words"])

    def test_an_unexpected_marker_is_never_replaced(self):
        target = self.home.root / "other"
        target.write_text("keep")
        (self.home.root / "show-words").symlink_to(target)
        with self.assertRaisesRegex(ValueError, "show-words"):
            self.set(show_words=False, hide_last_preview=True)
        self.assertEqual(target.read_text(), "keep")
        self.assertFalse(self.call("status")["hide_last_preview"])


class Sounds(unittest.TestCase):
    def test_tests_never_reach_the_desktop(self):
        with self.assertRaisesRegex(RuntimeError, "disabled in tests"):
            settings.sounds()
