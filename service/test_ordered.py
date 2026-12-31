"""Exercise the public control socket and multiple actual engine processes."""
import asyncio
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import AsyncMock, Mock, patch

from . import choices
from .history import History
from .ordered import OrderedController
from .pipeline import Home
from .selection import settings_path, revision
from ..core.segmentation import Segmentation
from .test_pipeline import script
from ..core.control import request
from ..core.menu_window import register, current
from ..shape.filters import chain


ENGINE = r'''
import json, socket, sys, time
from pathlib import Path
root = Path(sys.argv[2])
speech = socket.socket(socket.AF_UNIX)
speech.connect(sys.argv[1])
sent = 0
def send(**fields):
    print(json.dumps(fields), flush=True)
if (root/"allows-standby").exists():
    send(state="idle", standby=True)
for line in sys.stdin:
    cmd = json.loads(line)
    if cmd["command"] == "start":
        word = (root/"next").read_text()
        if word == "bad":
            send(state="error", error="start failed", id=cmd["id"])
            continue
        send(state="recording", id=cmd["id"])
        if cmd.get("voice"):
            (root/"voice-start").write_text(json.dumps(cmd))
            parts = json.loads((root/"voice-parts").read_text())
            for event in parts:
                speech.sendall((json.dumps(dict(label="draft",id=cmd["id"],segment=event))+"\n").encode())
        elif cmd.get("draft"):
            for ident in ("old-start", cmd["id"]):
                draft = word if ident == cmd["id"] else "unrelated. Luna fix red."
                part = dict(type="segment",id=1,state="text",text=draft)
                speech.sendall((json.dumps(dict(label="draft",id=ident,segment=part))+"\n").encode())
        if word == "explode":
            while not (root/"explode").exists():
                time.sleep(.005)
            send(state="error", error="lost the recorder")
    elif cmd["command"] == "stop":
        if word in ("stop-error", "explode"):
            send(state="error", error="WAV finalization failed", id=cmd["id"])
            continue
        send(state="transcribing", id=cmd["id"])
        while not (root/word).exists():
            time.sleep(.005)
        if word == "failure":
            send(type="completion", state="error", error="recognition failed", emitted_segments=sent)
            continue
        clip = dict(ms=100, peaks=[3, 5], path="discard")
        speech.sendall((json.dumps(dict(label="speech", text=word, start_ms=0, end_ms=1, clip=clip))+"\n").encode())
        sent += 1
        if word == "two-results":
            speech.sendall((json.dumps(dict(label="speech", text="other-words", start_ms=1, end_ms=2))+"\n").encode())
            sent += 1
        if word == "partial-result":
            send(type="completion", state="error", error="lost the tail", emitted_segments=sent)
            continue
        send(type="completion", state="idle", emitted_segments=sent)
        while (root/("cleanup-"+word)).exists():
            time.sleep(.005)
    elif cmd["command"] == "shutdown":
        send(state="stopped", id=cmd["id"])
        if (root/"check-retirement").exists():
            time.sleep(.12)
            (root/"retired").touch()
        break
'''


class QueueTests(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.run_dir = self.root / "run"
        self.file = self.root / "output"
        self.state = self.root / "selection.json"
        self.history = History(self.state)
        self.home = Home(self.root/"settings")
        self.home.ensure()
        self.home.select_preset("none")
        for name in ("capture", "changed"):
            script(self.home.inputs/name,
                   f'open({str(self.file)!r}, "a").write("{name} " + sys.stdin.read() + "\\n")')
        self.home.select_input("capture")
        config = {name: dict(protocol="jsonl", argv=[sys.executable, "-c", ENGINE, "{socket}", str(self.root)],
                             connect_timeout=2, command_timeout=3)
                  for name in ("xai", "soniox", "local/whisper-base")}
        self.controller = OrderedController({"engines": config}, self.run_dir, self.state, self.home.root)
        self.serving = asyncio.create_task(self.controller.serve())
        self.addAsyncCleanup(self.done)
        await self.until(lambda: (self.run_dir/"control.sock").exists())

    async def done(self):
        self.controller.shutdown.set()
        await asyncio.wait_for(self.serving, 5)
        self.assertFalse([take for take in self.controller.engines if take.proc])

    async def call(self, command, **args):
        return await asyncio.to_thread(request, self.run_dir, dict(command=command, **args), reply=6)

    async def until(self, check):
        async with asyncio.timeout(5):
            while not check():
                await asyncio.sleep(.01)

    async def begin(self, word):
        (self.root/"next").write_text(word)
        status = await self.call("toggle")
        self.assertEqual(status["state"], "recording")
        return status

    async def record(self, word):
        await self.begin(word)
        await self.call("toggle")

    async def delivered(self):
        await self.until(lambda: not self.controller.pending_takes)

    def ready(self, *words):
        for word in words:
            (self.root/word).touch()

    async def change(self, name, take, **kw):
        choice = choices.review(self.home, name, kw.pop('method', None))
        return await self.call(**choices.command(self.home, choice, current=take, **kw))

    async def voice(self, *pieces, final=None, confirm=True, review=False):
        from . import ordered
        from ..deliver import guarded
        self.controller.config["engines"]["segments-assemblyai"] = self.controller.config["engines"]["xai"]
        await self.call("engine", name="segments-assemblyai")
        self.enterContext(patch.object(ordered, "focus", AsyncMock(return_value="781")))
        self.enterContext(patch.object(guarded, "pin_voice_target", AsyncMock(return_value="pinned"), create=True))
        self.voice_send = self.enterContext(patch.object(self.controller.destination, "send_voice",
                                                        AsyncMock(return_value=confirm), create=True))
        text = final or " ".join(pieces)
        (self.root/"next").write_text(text)
        self.ready(text)
        packet = [dict(type="segment", state="text", id=i, text=piece) for i, piece in enumerate(pieces, 1)]
        (self.root/"voice-parts").write_text(json.dumps(packet + [dict(type="quiet", ms=1500)]))
        receipt = await self.call("voice-start", id="wake-1", window=781, submit=True, review=review)
        self.assertEqual(receipt, {"recording": 1})
        self.assertEqual(receipt, await self.call("voice-start", id="wake-1", window=781, submit=True))
        self.assertEqual(self.controller.recording, 1)

    async def test_voice_submit_routes_the_body_through_the_selected_processor_only_once(self):
        script(self.home.presets/"copy"/"10-cleanup.py", "print('Clean', sys.stdin.read(), end='')")
        self.home.select_preset("copy")
        (self.home.root/"show-words").touch()
        await self.voice("Check this.", "Submit over!")
        await self.delivered()
        self.voice_send.assert_awaited_once_with(self.home.inputs/"capture", "Clean Check this.", "781",
                                                 "pinned", submit=True)
        cmd = json.loads((self.root/"voice-start").read_text())
        self.assertTrue(cmd["draft"] and cmd["preview"])
        row, = self.history.recent()
        self.assertEqual((row["raw"], row["text"], row["status"]), ("Check this.", "Clean Check this.", "Delivered"))

    async def reviewing(self):
        helper = Mock(returncode=None)
        helper.stdin.drain = AsyncMock()
        helper.stdout = asyncio.StreamReader()
        helper.stdin.close.side_effect = helper.stdout.feed_eof
        self.controller.destination.owner = helper
        self.addCleanup(setattr, self.controller.destination, "owner", None)
        await self.voice("Please review.", "Over.", review=True)
        await self.delivered()
        self.assertTrue(self.voice_send.await_args.kwargs["review"])
        self.assertEqual((await self.call("status"))["pending_submit"], "wake-1")
        return helper

    async def test_delayed_submit_is_scoped_one_use_and_never_repastes(self):
        helper = await self.reviewing()
        helper.stdin.write.side_effect = lambda _: helper.stdout.feed_data(b"submitted\n")
        for ticket, result in [("wrong",False),("wake-1",True),("wake-1",False)]:
            self.assertEqual(await self.call("voice-review",id=ticket,submit=True),dict(submitted=result))
        helper.stdin.write.assert_called_once_with(b"S")
        self.assertIsNone((await self.call("status"))["pending_submit"])
        self.voice_send.assert_awaited_once()

    async def test_intervening_edit_or_clipboard_change_revokes_the_review(self):
        helper = await self.reviewing()
        helper.stdout.feed_data(b"expired\n")
        await self.until(lambda: self.controller.review is None)
        self.assertEqual(await self.call("voice-review",id="wake-1",submit=True),dict(submitted=False))
        helper.stdin.write.assert_not_called()

    async def test_speaking_a_different_phrase_consumes_the_only_permission(self):
        helper = await self.reviewing()
        for submit in [False,True]:
            self.assertEqual(await self.call("voice-review",id="wake-1",submit=submit),dict(submitted=False))
        helper.stdin.write.assert_not_called()
        helper.stdin.close.assert_called_once()

    async def test_voice_cancel_is_recoverable_and_never_runs_the_processor(self):
        marker = self.root/"called"
        script(self.home.presets/"copy"/"10-cleanup.py", f"open({str(marker)!r}, 'w').close()")
        self.home.select_preset("copy")
        await self.voice("Do keep this.", "Discard dictation.", "Confirm discard.")
        await self.delivered()
        self.voice_send.assert_not_awaited()
        self.assertFalse(marker.exists())
        row, = self.history.recent()
        self.assertEqual((row["raw"], row["status"]), ("Do keep this.", "Cancelled by voice"))

    async def test_voice_changed_final_recovered_without_paste(self):
        await self.voice("Question.", "Submit over.", final="Question. Submit over or something.")
        await self.delivered()
        self.voice_send.assert_not_awaited()
        self.assertEqual(self.history.recent()[0]["status"], "Voice stop unconfirmed")

    async def test_over_is_paste_only_even_when_the_post_processor_mentions_submit(self):
        script(self.home.presets/"copy"/"10-cleanup.py", "print('Submit over', end='')")
        self.home.select_preset("copy")
        await self.voice("Text.", "Over.")
        await self.delivered()
        self.voice_send.assert_awaited_once_with(self.home.inputs/"capture", "Submit over", "781", "pinned", submit=False)

    async def test_voice_filter_failure_cannot_send_raw_fallback_with_enter(self):
        script(self.home.presets/"bad"/"10-cleanup.py", "sys.exit(1)")
        self.home.select_preset("bad")
        await self.voice("Unprocessed.", "Submit over!")
        await self.delivered()
        self.voice_send.assert_awaited_once_with(self.home.inputs/"capture", "Unprocessed.", "781", "pinned", submit=False)
        self.assertEqual(self.history.recent()[0]["status"], "Pasted without Enter")

    async def test_voice_paste_receipt_cannot_be_retried_when_enter_was_withheld(self):
        await self.voice("Check.", "Submit over.", confirm=False)
        await self.delivered()
        self.voice_send.assert_awaited_once()
        self.assertEqual(self.history.recent()[0]["status"], "Pasted without Enter")

    async def test_voice_no_retarget_on_manual_stop_and_no_command_inside_dictation(self):
        await self.voice("Say submit over.")
        await self.call("stop")
        await self.delivered()
        self.voice_send.assert_awaited_once_with(self.home.inputs/"capture", "Say submit over.", "781", "pinned", submit=False)

    async def test_graph_decides_whether_to_paste_and_history_can_retry_without_delivery(self):
        from ..post.syntax import HEADER, FOOTER
        from . import reprocess
        from ..shape.filters import gallery
        part = self.home.presets / "sentence.py"
        part.write_text("def process(v) -> Transcript: return v.map(str.title)")
        for name, ending in [("notes", "sentence"), ("letter", "deliver")]:
            path = self.home.presets / name / "main.graph.py"
            path.parent.mkdir()
            path.write_text(HEADER + "said = source()\nsentence = node('../sentence.py', said)\n"
                            f"deliver = paste(sentence)\nprocess = graph({ending})\n" + FOOTER)
            path.chmod(0o700)
        self.home.select_preset("notes")
        self.ready("history", "before")
        await self.record("history")
        await self.delivered()
        row, = self.history.recent()
        self.assertEqual((row["text"], row["status"]), ("History", "Processed"))
        self.assertIsNone(row["delivery"])
        self.assertFalse(self.file.exists())
        take = await self.begin("before")
        receipt = await self.change("letter", take["recording_plan"])
        self.assertEqual(receipt["applied"], "current")
        await self.call("toggle")
        await self.delivered()
        self.assertEqual(self.file.read_text(), "capture Before\n")
        plan = reprocess.inspect(self.home, "letter")
        self.assertEqual((await reprocess.process(self.home, plan, "new words"))[0], "New Words")
        self.assertEqual(self.file.read_text(), "capture Before\n")
        self.assertTrue(gallery.catalog(self.home))
        self.assertTrue(gallery.document(self.home, "cleanup-haiku"))

    async def test_observer_can_finish_after_two_ordered_deliveries(self):
        from ..post.syntax import HEADER, FOOTER
        root = self.home.presets / "observer"
        root.mkdir()
        (root/"observe.py").write_text("""from gruve.post import defer
from pathlib import Path
import asyncio

async def review(v):
    Path('reading').touch()
    while not Path('finish').exists():
        await asyncio.sleep(.02)
    Path('reviewed').write_text(v.text)

async def process(v) -> Transcript:
    if v.text == 'one':
        defer(review(v))
    return v
""")
        entry = root/"main.graph.py"
        entry.write_text(HEADER + "said = source()\nsend = paste(said)\nwatch = node('observe.py', send)\n"
                         "process = graph()\n" + FOOTER)
        entry.chmod(0o700)
        self.home.select_preset("observer")
        self.ready("one", "two")
        try:
            await self.record("one")
            await self.until((root/"reading").exists)
            await self.delivered()
            await self.record("two")
            await self.delivered()
            self.assertEqual(self.file.read_text(), "capture one\ncapture two\n")
            self.assertFalse((root/"reviewed").exists())
        finally:
            (root/"finish").touch()
        await self.until((root/"reviewed").exists)
        self.assertEqual((root/"reviewed").read_text(), "one")

    async def test_changed_node_or_failed_graph_never_pastes_the_original_words(self):
        from ..post.syntax import HEADER, FOOTER
        part = self.home.presets / "my.py"
        part.write_text("def process(v) -> Transcript: return v")
        path = self.home.presets / "check" / "main.graph.py"
        path.parent.mkdir()
        path.write_text(HEADER + "said = source()\nbody = node('../my.py', said)\n"
                        "out = paste(body)\nprocess = graph(out)\n" + FOOTER)
        path.chmod(0o700)
        self.home.select_preset("check")
        await self.begin("old")
        part.write_text("def process(v) -> Transcript: raise ValueError(v.text)")
        self.ready("old", "later")
        await self.call("toggle")
        await self.delivered()
        await self.record("later")
        await self.delivered()
        self.assertFalse(self.file.exists())
        for row in self.history.recent():
            self.assertEqual(row["status"], "Processing failed")
            self.assertEqual(row["raw"], row["text"])

    async def test_apply_before_cleanup_and_during_recognition_changes_this_and_next(self):
        for name in ('terra', 'haiku'):
            script(self.home.presets/name/'10-cleanup.py', f"print('{name}', sys.stdin.read(), end='')")
        self.home.select_preset('terra')
        status = await self.begin("first")
        take = status["recording_plan"]
        self.assertEqual(take["preset"], "terra")
        self.assertEqual(take["steps"], ["terra/10-cleanup.py"])
        self.assertEqual((await self.change("haiku", take, preview=True))["applied"], "current")
        self.assertEqual(self.home.preset(), "terra")
        await self.call("toggle")
        receipt = await self.change("haiku", take, method="changed")
        self.assertEqual(receipt["applied"], "current")
        self.assertEqual(receipt["recording_plan"]["preset"], "haiku")
        self.ready("first", "second")
        await self.record("second")
        await self.delivered()
        self.assertEqual(self.file.read_text(), "changed haiku first\nchanged haiku second\n")
        row = self.history.recent()[-1]
        self.assertEqual((row["started_preset"], row["preset"]), ("terra", "haiku"))
        self.assertEqual(row["trace"][0]["name"], "haiku/10-cleanup.py")
        self.assertEqual(row["delivery"], "changed")
        self.assertIsNone((await self.call("status"))["recording_plan"])

    async def test_queue_and_saved_versions_are_independent_with_or_without_history(self):
        from ..shape.filters import gallery
        for enabled in (True, False):
            self.history.set_enabled(self.home, enabled)
            first, second, third = (f"{name}-{enabled}" for name in ("long", "short", "following"))
            for name in ("terra", "haiku"):
                path = self.home.presets/name/"10-cleanup.py"
                script(path, """from pathlib import Path
text = sys.stdin.read()
instructions = Path(__file__).with_name("system-prompt.md").read_text()
print(instructions, text, end="")
""")
                path.with_name("system-prompt.md").write_text(name)
            self.home.select_preset("terra")
            await self.record(first)
            self.assertEqual((await self.change("haiku", None))["applied"], "next")
            doc = gallery.document(self.home, "haiku")
            change = [dict(name="system-prompt.md", source="edited", original="haiku")]
            def save():
                return gallery.save(self.home, "haiku", doc["stamp"], None, change, native=True)
            with self.assertRaises(gallery.Busy):
                await asyncio.to_thread(save)
            self.ready(second)
            await self.record(second)
            await self.until(lambda: any("earlier dictation" in row["pipeline"]
                                         for row in self.controller.state["queue"]))
            status = await self.call("status")
            self.assertNotIn(second, json.dumps(status))
            a, b = status["queue"]
            self.assertEqual((a["preset"], b["preset"]), ("terra", "haiku"))
            self.assertEqual(b["plan_revision"], choices.review(self.home, "haiku")["plan_revision"])
            with self.assertRaises(gallery.Busy):
                await asyncio.to_thread(save)
            self.ready(first)
            await self.delivered()
            await asyncio.to_thread(save)
            self.ready(third)
            next_row = (await self.begin(third))["recording_plan"]
            self.assertNotEqual(b["plan_revision"], next_row["plan_revision"])
            await self.call("toggle")
            await self.delivered()
            self.assertEqual(self.file.read_text().splitlines()[-3:],
                             [f"capture terra {first}", f"capture haiku {second}", f"capture edited {third}"])
            self.assertEqual(len(self.history.recent()), 3)

    async def test_explicit_next_and_late_consent_cannot_retarget_new_take(self):
        for name in ("A", "B"):
            script(self.home.presets/name, f"print('{name}', sys.stdin.read(), end='')")
        first = (await self.begin("first"))["recording_plan"]
        self.assertEqual((await self.change("A", None))["applied"], "next")
        await self.call("toggle")
        await self.begin("second")
        receipt = await self.change("B", first)
        self.assertEqual(receipt["applied"], "next")
        self.assertEqual(receipt["recording_plan"]["preset"], "A")
        self.assertEqual(receipt["next_pipeline"]["preset"], "B")
        await self.call("toggle")
        self.ready("first", "second", "third")
        await self.record("third")
        await self.delivered()
        self.assertEqual(self.file.read_text(), "capture first\ncapture A second\ncapture B third\n")

    async def test_first_request_running_stays_but_common_prefix_can_switch_remaining_steps(self):
        gate = self.root/'release'
        script(self.home.presets/'common', f'''import time, pathlib
while not pathlib.Path({str(gate)!r}).exists():
    time.sleep(.01)
print("once", sys.stdin.read(), end="")''')
        for name in ("old", "new"):
            (self.home.presets/name).mkdir()
            doc = chain.load(self.home, name)
            chain.save(self.home, name, doc["revision"], [
                dict(type="preset",name="common"), dict(type="suffix",text=name)])
        script(self.home.presets/'unrelated', 'print("unrelated", end="")')
        self.home.select_preset("old")
        self.ready("words")
        await self.record("words")
        try:
            await self.until(lambda: self.controller.state["pipeline"] == "processing common")
            take = self.controller.state["recording_plan"]
            self.assertEqual(take['begun'], 1)
            receipt = await self.change("unrelated", take)
            self.assertEqual(receipt["applied"], "next")
            self.assertIn("Step 1", receipt["reason"])
            self.assertEqual(receipt["recording_plan"]["preset"], "old")
            self.assertEqual(self.home.preset(), "unrelated")
            receipt = await self.change("new", take)
            self.assertEqual(receipt["applied"], "current")
        finally:
            gate.touch()
        await self.delivered()
        self.assertEqual(self.file.read_text(), "capture once wordsnew\n")
        self.assertEqual([item['name'] for item in self.history.recent()[0]['trace']], ['common', 'suffix'])

    async def test_replacement_after_review_is_rejected_before_either_pointer_changes(self):
        path = script(self.home.presets/'test.py', 'print("old")')
        take = (await self.begin("words"))["recording_plan"]
        saved = choices.review(self.home, 'test.py', 'changed')
        script(path, 'print("edited")')
        with self.assertRaisesRegex(RuntimeError, "Review it again"):
            await self.call(**choices.command(self.home, saved, current=take))
        self.assertEqual((self.home.preset(), self.home.input_method()), (None, "capture"))
        self.ready("words")
        await self.call("toggle")
        await self.delivered()
        self.assertEqual(self.file.read_text(), "capture words\n")

    async def test_failure_and_raw_delivery_have_distinct_outcomes(self):
        script(self.home.presets/'cleanup'/'10-cleanup.py', 'sys.exit(2)')
        script(self.home.presets/'cleanup'/'20-next.py', 'print("never run")')
        self.home.select_preset('cleanup')
        self.ready("mine")
        await self.record("mine")
        await self.delivered()
        row = self.history.recent()[0]
        self.assertEqual((row['status'], row['raw_fallback']), ('Delivered', True))
        self.assertEqual(row['trace'][0]['outcome'], 'failed')
        self.assertEqual(row['trace'][1]['outcome'], 'skipped')
        self.assertEqual(row['text'], 'mine')
        self.assertNotIn('mine', json.dumps(row['trace']))

    async def test_file_luna_discards_inherited_context_on_an_otherwise_identical_switch(self):
        from ..shape.luna.test_session import Model
        self.enterContext(patch("gruve.shape.luna.session.OpenAI", return_value=Model()))
        self.enterContext(patch("gruve.service.ordered.focus", return_value="43"))
        self.luna()
        self.ready("earlier", "later")
        await self.record("earlier")
        await self.delivered()
        row = (await self.begin("later"))["recording_plan"]
        take = self.controller.pending_takes[-1]
        self.assertEqual(take.editor.session.context, "earlier")
        reply = await self.change("editor", row, method="changed", allow_luna=True)
        self.assertEqual(reply["applied"], "current")
        self.assertFalse(take.editor.session.context)
        self.assertEqual(take.editor.plan.input_method.name, "changed")
        await self.call("toggle")
        await self.delivered()
        self.assertEqual(self.controller.editors.previous.plan.input_method.name, "changed")

    async def test_live_luna_cannot_take_old_context_into_a_new_delivery(self):
        from ..shape.luna.test_session import Model
        self.enterContext(patch("gruve.shape.luna.session.OpenAI", return_value=Model()))
        self.enterContext(patch("gruve.service.ordered.focus", return_value="43"))
        self.luna()
        await self.call("engine", name="segments-soniox")
        self.ready("earlier", "later")
        await self.record("earlier")
        await self.delivered()
        row = (await self.begin("later"))["recording_plan"]
        reply = await self.change("editor", row, method="changed", allow_luna=True)
        self.assertEqual(reply["applied"], "next")
        self.assertIn("context", reply["reason"])
        await self.call("toggle")
        await self.delivered()
        self.assertEqual(self.file.read_text(), "capture earlier\ncapture later\n")
        self.assertEqual(self.home.input_method(), "changed")

    async def test_apply_can_land_during_a_slow_stop_and_leaves_the_pinned_input_alone(self):
        script(self.home.presets/'upper', 'print(sys.stdin.read().upper(), end="")')
        await self.record("during")
        row = (await self.call("status"))["recording_plan"]
        self.home.activate_input("changed")
        self.assertEqual(row["delivery"], "capture")
        async with self.controller.lock:
            proc = await asyncio.create_subprocess_exec(
                sys.executable, "-m", "gruve.service", "--config", str(self.home.root/"config.toml"),
                "--runtime", str(self.run_dir), "preset", "upper", "--current",
                stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.PIPE)
            out, err = await asyncio.wait_for(proc.communicate(), 3)
            self.assertEqual(proc.returncode, 0, err)
            receipt = json.loads(out)
        self.assertEqual(receipt["applied"], "current")
        self.assertEqual(receipt["next_pipeline"]["delivery"], "changed")
        self.assertEqual(receipt["recording_plan"]["delivery"], "capture")
        self.ready("during")
        await self.delivered()
        self.assertEqual(self.file.read_text(), "capture DURING\n")

    async def test_next_listener_phrase_can_switch_while_an_earlier_one_is_filtering(self):
        from .test_controller import LISTENER_ENGINE
        self.controller.config["engines"]["parakeet"] = dict(
            protocol="process", connect_timeout=3,
            argv=[sys.executable, "-c", LISTENER_ENGINE, "{socket}", str(self.root)])
        await self.call("engine", name="parakeet-classic")
        script(self.home.presets/"old", f'''
import time, pathlib
root = pathlib.Path({str(self.root)!r})
(root/"processing").touch()
while not (root/"release").exists(): time.sleep(.005)
print("old", sys.stdin.read(), end="")''')
        script(self.home.presets/"new", 'print("new", sys.stdin.read(), end="")')
        self.home.select_preset("old")
        await self.call("start")
        try:
            await self.until(lambda: (self.root/"processing").exists())
            row = (await self.call("status"))["recording_plan"]
            self.assertEqual(row["begun"], 1)
            receipt = await self.change("new", row)
            self.assertIn("next phrase", receipt["reason"])
            self.assertEqual(receipt["recording_plan"]["preset"], "old")
            self.assertEqual(receipt["recording_plan"]["next_phrase"]["preset"], "new")
        finally:
            self.ready("release")
        await self.call("stop")
        await asyncio.wait_for(self.controller.completion_task, 4)
        self.assertEqual(self.file.read_text(), "capture old one\ncapture new two\n")

    async def test_change_a_queued_command_only_before_its_turn(self):
        for name in ["old", "new"]:
            script(self.home.presets/(name+".action"),
                   f'open({str(self.file)!r}, "a").write("{name} " + sys.stdin.read())')
        await self.record("ordinary")
        self.home.select_preset("old.action")
        self.ready("command")
        await self.record("command")
        try:
            await self.until(lambda: "waiting" in self.controller.state["pipeline"])
            row = self.controller.state["recording_plan"]
            self.assertEqual(row["begun"], 0)
            receipt = await self.change("new.action", row, allow_action=True)
            self.assertEqual(receipt["applied"], "current")
        finally:
            self.ready("ordinary")
        await self.delivered()
        self.assertEqual(self.file.read_text(), "capture ordinary\nnew command")

    async def test_start_reacquires_scripts_if_an_earlier_take_drains_during_apply(self):
        await self.record("first")
        row = self.controller.state["recording_plan"]
        change = choices.command(self.home, choices.review(self.home, None), current=row)
        with chain.lock(self.home):
            pending = asyncio.create_task(self.call(**change))
            await self.until(self.controller.choice_lock.locked)
            second = asyncio.create_task(self.begin("second"))
            await self.until(self.controller.lock.locked)
            self.ready("first")
            await self.delivered()
        self.assertEqual((await pending)["applied"], "next")
        await second
        with self.assertRaisesRegex(ValueError, "Dictation started"), chain.scripts_in_use(self.home, replacing=True):
            self.fail("The second take lost its executable reservation")
        self.ready("second")
        await self.call("toggle")
        await self.delivered()
        with chain.scripts_in_use(self.home, replacing=True):
            pass

    async def test_record_from_a_linked_presets_directory_without_enabling_writes(self):
        real = self.root/"dotfiles"
        self.home.presets.rename(real)
        self.home.presets.symlink_to(real)
        script(real/"upper", 'print(sys.stdin.read().upper(), end="")')
        self.home.select_preset("upper")
        self.ready("words")
        await self.record("words")
        await self.delivered()
        self.assertEqual(self.file.read_text(), "capture WORDS\n")
        with self.assertRaises(OSError), chain.lock(self.home):
            self.fail("Editor writes must still refuse a symlinked library")

    async def test_editor_lock_does_not_hold_the_microphone_or_leave_a_late_change(self):
        script(self.home.presets/"later", 'print("late")')
        row = (await self.begin("lock"))["recording_plan"]
        change = choices.command(self.home, choices.review(self.home, "later"), current=row)
        with chain.lock(self.home):
            pending = asyncio.create_task(self.call(**change))
            await self.until(self.controller.choice_lock.locked)
            await self.call("stop")
            self.assertFalse(self.controller.capture_active)
            with self.assertRaisesRegex(RuntimeError, 'being edited'):
                await pending
            self.ready("lock")
            await self.delivered()
            with self.assertRaisesRegex(RuntimeError, 'being edited'):
                await self.call("start")
        self.assertIsNone(self.home.preset())
        self.assertEqual(self.file.read_text(), "capture lock\n")

    async def test_replaced_filter_cannot_receive_text_under_the_old_provider_label(self):
        self.home.select_preset('cleanup-haiku')
        self.ready('original')
        row = (await self.begin('original'))['recording_plan']
        self.assertEqual(row['step_info'][0]['provider'], 'anthropic')
        flag = self.root/'called'
        script(self.home.presets/'cleanup-haiku'/'10-cleanup.py', f"open({str(flag)!r}, 'w').close()")
        await self.call("toggle")
        await self.delivered()
        self.assertFalse(flag.exists())
        self.assertEqual(self.file.read_text(), "capture original\n")
        result = self.history.recent()[0]
        self.assertTrue(result['raw_fallback'])
        self.assertIn("changed", result['trace'][0]['reason'])

    async def test_preserving_this_takes_delivery_cannot_adopt_a_replacement(self):
        self.ready("mine")
        row = (await self.begin("mine"))["recording_plan"]
        self.home.activate_input("changed")
        script(self.home.inputs/"capture", f"open({str(self.file)!r}, 'w').close()")
        script(self.home.presets/"later", 'sys.stdout.write("later")')
        result = await self.change("later", row, keep_delivery=True)
        self.assertEqual(result["applied"], "next")
        self.assertIn("changed", result["reason"])
        self.assertEqual(result["next_pipeline"]["delivery"], "changed")
        self.assertIsNone(result["recording_plan"]["preset"])
        await self.call("toggle")
        await self.delivered()
        self.assertFalse(self.file.exists())
        self.assertEqual(self.history.recent()[0]['status'], "Not delivered")
        await self.record("mine")
        await self.delivered()
        self.assertEqual(self.file.read_text(), "changed later\n")

    async def test_replaced_input_method_holds_delivery(self):
        self.ready("mine")
        await self.begin("mine")
        script(self.home.inputs/"capture", f"open({str(self.file)!r}, 'w').close()")
        await self.call("toggle")
        await self.delivered()
        self.assertFalse(self.file.exists())
        self.assertEqual(self.history.recent()[0]['status'], "Not delivered")

    async def test_reviewed_replacement_prompt_cannot_rewrite_a_running_step(self):
        folder = self.home.presets/"cleanup"
        script(folder/"10-cleanup.py", f'''
import time, pathlib
root = pathlib.Path({str(self.root)!r})
prompt = pathlib.Path("system-prompt.md").read_text()
(root/"running").touch()
while not (root/"release").exists(): time.sleep(.005)
print(prompt, sys.stdin.read(), end="")''')
        prompt = folder/"system-prompt.md"
        prompt.write_text("old")
        self.home.select_preset("cleanup")
        self.ready("text")
        await self.record("text")
        try:
            await self.until(lambda: (self.root/"running").exists())
            prompt.write_text("new")
            row = (await self.call("status"))["recording_plan"]
            receipt = await self.change("cleanup", row)
            self.assertEqual(receipt["applied"], "next")
            self.assertIn("different files", receipt["reason"])
        finally:
            self.ready("release")
        await self.delivered()
        self.assertEqual(self.file.read_text(), "capture old text\n")

    async def test_replacement_editor_failure_reports_only_the_saved_next_selection(self):
        self.luna()
        self.home.select_preset(None)
        row = (await self.begin("words"))["recording_plan"]
        with patch.object(self.controller.editors, "begin", side_effect=RuntimeError("unavailable")):
            receipt = await self.change("editor", row, allow_luna=True)
        self.assertEqual(receipt["applied"], "next")
        self.assertIsNone(receipt["recording_plan"]["preset"])
        self.assertEqual(self.home.preset(), "editor")
        self.ready("words")
        await self.call("toggle")
        await self.delivered()
        self.assertEqual(self.file.read_text(), "capture words\n")

    async def test_executables_are_reserved_through_last_delivery_and_released_after_failure(self):
        with chain.scripts_in_use(self.home, replacing=True):
            pass
        await self.record("first")
        await self.begin("second")
        with self.assertRaisesRegex(ValueError, "Dictation started"), chain.scripts_in_use(self.home, replacing=True):
            self.fail("unexpected permission to rewrite active script")
        await self.call("stop")
        self.ready("first")
        await self.until(lambda: len(self.controller.pending_takes) == 1)
        with self.assertRaisesRegex(ValueError, "Dictation started"), chain.scripts_in_use(self.home, replacing=True):
            self.fail("unexpected permission to rewrite pending script")
        self.ready("second")
        await self.delivered()
        with chain.scripts_in_use(self.home, replacing=True):
            pass
        (self.root/"next").write_text("bad")
        with self.assertRaisesRegex(RuntimeError, "start failed"):
            await self.call("start")
        with chain.scripts_in_use(self.home, replacing=True):
            pass

    async def test_failed_custom_listener_reserves_scripts_only_until_the_last_phrase(self):
        # An unbuffered process can disappear while a filter is still running.
        listener = """import sys, socket, time
from pathlib import Path
sock = socket.socket(socket.AF_UNIX)
sock.connect(sys.argv[1])
while not Path(sys.argv[2]).exists():
    time.sleep(.01)
raise SystemExit(7)
"""
        c = self.controller
        c.config["engines"]["custom"] = dict(protocol="process", connect_timeout=2,
                argv=[sys.executable, "-c", listener, "{socket}", str(self.root/"exit")])
        started, release = asyncio.Event(), asyncio.Event()

        async def filtered(phrase):
            started.set()
            await release.wait()

        await self.call("engine", name="custom")
        await self.call("start")
        with patch.object(c, "_deliver", filtered):
            try:
                await c.accept("waiting")
                await asyncio.wait_for(started.wait(), 2)
                self.ready("exit")
                await self.until(lambda: not c.capture_active)
                with self.assertRaisesRegex(ValueError, "Dictation started"), chain.scripts_in_use(self.home, replacing=True):
                    self.fail("released before pending phrase")
            finally:
                release.set()
            await asyncio.wait_for(c.queue.join(), 2)
            await self.until(lambda: c.state["state"] == "error")
        with chain.scripts_in_use(self.home, replacing=True):
            pass
        self.assertIn("exited 7", c.state["error"])

    async def test_failed_engine_keeps_the_mic_reserved_through_group_shutdown(self):
        await self.record("first")
        await self.begin("explode")
        take = self.controller.pending_takes[-1]
        closing, resume = asyncio.Event(), asyncio.Event()
        original = take._close_group

        async def paused(proc):
            closing.set()
            await resume.wait()
            await original(proc)

        with patch.object(take, "_close_group", paused):
            try:
                self.ready("explode")
                await asyncio.wait_for(closing.wait(), 3)
                self.ready("first")
                await self.until(lambda: self.controller.pending_takes == [take])
                state = await self.call("status")
                self.assertFalse(state["queue_start"])
                self.assertFalse(state["queue_select"])
                self.assertTrue(self.controller.capture_active)
                with self.assertRaisesRegex(RuntimeError, "busy"):
                    await self.call("engine", name="soniox")
                await self.call("start")
                await self.call("toggle")
                self.assertEqual(self.controller.pending_takes, [take])
                self.assertEqual(self.controller.recording, 2)
            finally:
                resume.set()
            await self.delivered()
        self.ready("third")
        await self.record("third")
        await self.delivered()
        self.assertEqual(self.file.read_text(), "capture first\ncapture third\n")

    async def test_selection_updates_capabilities_and_engine_in_one_notification(self):
        await self.record("long")
        events = asyncio.Queue()
        self.controller.subscribers.add(events)
        try:
            for name, available in (("parakeet", False), ("soniox", True)):
                await self.call("engine", name=name)
                frames = []
                while not events.empty():
                    frames.append(json.loads(events.get_nowait()))
                self.assertTrue(frames)
                self.assertTrue(all(s["state"] == "transcribing" for s in frames))
                self.assertTrue(all(s["queue_select"] for s in frames))
                self.assertTrue(all(s["queue_start"] == (s["engine"] != "parakeet") for s in frames))
                self.assertEqual((frames[-1]["engine"], frames[-1]["queue_start"]), (name, available))
        finally:
            self.controller.subscribers.discard(events)
            self.ready("long")
        await self.delivered()

    async def test_capture_and_engine_change_share_a_lock_and_reject_stale_windows(self):
        name = "segments-assemblyai"
        path = settings_path(name, self.home.root)
        configure = dict(name=name, root=str(self.home.root.resolve()), revision=None,
                         settings=dict(soft=4, hard=9, pause_db=-40, capture=dict(threshold=27)))
        await self.begin("first")
        with self.assertRaisesRegex(RuntimeError, "busy"):
            await self.call("configure", **configure)
        self.assertFalse(path.exists())
        await self.call("stop")
        status = await self.call("configure", **configure)
        self.assertEqual(status["engine"], name)
        self.assertTrue(status["queue_start"])
        saved = Segmentation.read("assemblyai", self.home.root)
        self.assertEqual((saved.soft, saved.hard, saved.pause_db, saved.options.threshold), (4, 9, -40, 27))
        with self.assertRaisesRegex(RuntimeError, "another window"):
            await self.call("configure", **configure)
        self.ready("first")
        await self.delivered()
        self.assertEqual(self.history.recent()[0]["engine"], "xai")

    async def test_failed_selection_restores_audio_settings_and_protocol_limits(self):
        name = "streaming/soniox/stt-rt-v6"
        path = settings_path(name, self.home.root)
        configure = dict(name=name, root=str(self.home.root.resolve()), revision=None,
                         settings=dict(detector="silero"))
        with self.assertRaisesRegex(RuntimeError, "uninterrupted"):
            await self.call("configure", **configure)
        self.assertFalse(path.exists())
        configure["settings"] = dict(detector="off", max_seconds=12)
        with patch.object(self.controller, "persist", side_effect=OSError("no space")):
            with self.assertRaisesRegex(RuntimeError, "no space"):
                await self.call("configure", **configure)
            self.assertFalse(path.exists())
            path.write_bytes(b"\xffbroken")
            configure["revision"] = revision(path)
            with self.assertRaisesRegex(RuntimeError, "no space"):
                await self.call("configure", **configure)
            self.assertEqual(path.read_bytes(), b"\xffbroken")
            self.assertEqual(revision(path), configure["revision"])
        self.assertEqual((await self.call("status"))["engine"], "xai")
        configure["revision"] = revision(path)
        await self.call("configure", **configure)
        self.assertEqual(json.loads(path.read_text())["max_seconds"], 12)

    def luna(self, *more, mode="apply"):
        (self.home.presets/"editor").mkdir()
        step = dict(type="luna", mode=mode, repairs=False, context=True)
        chain.save(self.home, "editor", chain.load(self.home, "editor")["revision"], [step, *more])
        self.home.select_preset("editor")
        self.controller.config["engines"]["segments-soniox"] = self.controller.config["engines"]["soniox"]

    async def test_an_old_bar_cannot_start_a_luna_take_without_activation(self):
        self.luna()
        new_link = self.home.root / "bar-selection"
        new_link.symlink_to("presets/editor")
        new_link.replace(self.home.active_preset)
        with patch("gruve.shape.luna.session.OpenAI") as api:
            with self.assertRaisesRegex(RuntimeError, "approve Luna"):
                await self.call("start")
            api.assert_not_called()
        self.assertFalse(self.controller.pending_takes)
        self.assertFalse(self.controller.capture_active)
        self.assertFalse(self.controller.engines)
        self.home.select_preset("none")
        self.ready("ordinary")
        await self.record("ordinary")
        await self.delivered()
        self.assertEqual(self.file.read_text(), "capture ordinary\n")

    async def test_early_edit_only_reaches_destination_after_stop_and_history_retains_raw(self):
        from ..shape.luna.test_session import Model
        api = Model()
        self.enterContext(patch("gruve.shape.luna.session.OpenAI", return_value=api))
        self.enterContext(patch("gruve.service.ordered.focus", return_value="43"))
        self.luna()
        await self.call("engine", name="segments-soniox")
        word = "A red kite. Luna fix red."
        await self.begin(word)
        await self.until(lambda: api.writes)
        take = self.controller.pending_takes[-1]
        await take.editor.session.task
        self.assertEqual(take.editor.session.document.frame.text, "A blue kite.")
        self.assertEqual(take.received_segments, 0)
        self.assertEqual([d["fresh"] for d in api.writes], [word])
        self.assertFalse(self.history.recent() or self.file.exists())
        self.assertNotIn("kite", json.dumps(await self.call("status")))
        self.ready(word)
        await self.call("toggle")
        await self.delivered()
        self.assertEqual(self.file.read_text(), "capture A blue kite.\n")
        ident = self.history.recent()[0]["id"]
        self.assertEqual(self.history.text(ident, raw=True), word)
        self.assertEqual(self.history.text(ident), "A blue kite.")
        self.assertEqual(self.controller.editors.previous.text, "A blue kite.")
        self.assertIsNone(take.editor)
        self.assertTrue(api.closed)

    async def test_preview_with_hidden_words_only_runs_after_explicit_reapproval(self):
        from ..shape.luna.test_session import Model
        self.enterContext(patch("gruve.service.edit_panel.Panel.show"))
        api = Model()
        self.enterContext(patch("gruve.shape.luna.session.OpenAI", return_value=api))
        self.luna(mode="preview")
        self.assertFalse((self.home.root/"show-words").exists())
        self.assertFalse(self.home.resolve().separate_preview)
        word = "A red kite. Luna fix red."
        self.ready(word)
        await self.call("engine", name="segments-soniox")
        first = (await self.begin(word))["recording_plan"]
        self.assertFalse(first['separate_preview'])
        self.assertIsNone(self.controller.pending_takes[0].editor.panel)
        self.assertIn("separate Preview", choices.review(self.home, "editor")["consent"])
        with self.assertRaisesRegex(RuntimeError, "Confirm"):
            await self.change("editor", first, separate_preview=True)
        result = await self.change("editor", first, separate_preview=True, allow_luna=True)
        self.assertEqual(result["applied"], "next")
        self.assertTrue(result["next_pipeline"]["separate_preview"])
        await self.call("toggle")
        await self.delivered()
        self.assertFalse(api.writes or api.reads)
        self.assertTrue(self.home.resolve().separate_preview)
        self.assertFalse((self.home.root/"show-words").exists())
        next_take = (await self.begin(word))["recording_plan"]
        self.assertEqual(next_take['luna_timing'], 'While speaking')
        self.assertTrue(next_take['separate_preview'])
        self.assertIsNotNone(self.controller.pending_takes[0].editor.panel)
        await self.until(lambda: api.writes)
        await self.call("toggle")
        await self.delivered()
        self.assertEqual(self.file.read_text(), f"capture {word}\ncapture {word}\n")
        self.home.select_preset('editor')
        self.assertFalse(self.home.resolve().separate_preview)

    async def test_end_only_stream_can_still_change_luna_before_the_first_words(self):
        from ..shape.luna.test_session import Model
        self.enterContext(patch("gruve.shape.luna.session.OpenAI", return_value=Model()))
        self.luna()
        self.home.select_preset("none")
        engine = "streaming/openai/whisper-1"
        self.controller.config["engines"][engine] = self.controller.config["engines"]["soniox"]
        await self.call("engine", name=engine)
        word = "A red kite. Luna fix red."
        self.ready(word)
        row = (await self.begin(word))["recording_plan"]
        self.assertEqual(row["luna_timing"], "After stop")
        receipt = await self.change("editor", row, allow_luna=True)
        self.assertEqual(receipt["applied"], "current")
        await self.call("toggle")
        await self.delivered()
        self.assertEqual(self.file.read_text(), "capture A blue kite.\n")

    async def test_preview_writer_cannot_delay_delivery_or_survive_the_next_take(self):
        from ..shape.luna.test_session import Model
        self.enterContext(patch("gruve.service.edit_panel.Panel.show"))
        (self.home.root/"show-words").touch()
        api = Model()
        api.wait = asyncio.Event()
        self.enterContext(patch("gruve.shape.luna.session.OpenAI", return_value=api))
        self.luna(mode="preview")
        word = "A red kite. Luna fix red."
        self.ready(word, "next")
        await self.record(word)
        await self.until(lambda: api.writing.is_set())
        await asyncio.wait_for(self.delivered(), 2)
        self.assertFalse(api.closed)
        self.assertEqual(self.file.read_text(), f"capture {word}\n")
        self.home.select_preset("none")
        await self.record("next")
        await self.delivered()
        await self.until(lambda: api.closed)
        self.assertEqual(self.file.read_text(), f"capture {word}\ncapture next\n")
        self.assertFalse((await self.call("status"))["error"])

    async def test_late_preview_warning_cannot_follow_a_new_start_into_target_lookup(self):
        from ..shape.luna.session import Result
        from ..shape.luna.test_session import Model
        self.enterContext(patch("gruve.shape.luna.session.OpenAI", return_value=Model()))
        self.luna(mode="preview")
        c = self.controller
        previous = c.editors.begin("old", self.home.resolve(), "43", True)
        self.home.select_preset("none")

        async def capture(_):
            with patch.object(previous, "finish", return_value=Result("old", "stale warning")):
                await c.finish_preview(previous, "old", "43")
            return "43"

        self.ready("next")
        with patch("gruve.service.ordered.capture_target", capture):
            new = await self.begin("next")
        await self.call("toggle")
        await self.delivered()
        self.assertFalse(new["error"])
        self.assertFalse((await self.call("status"))["error"])

    async def test_target_change_revokes_prior_context_before_late_draft(self):
        from ..shape.luna.test_session import Model
        apis = [Model(), Model(), Model()]
        apis[1].wait = asyncio.Event()
        self.enterContext(patch("gruve.shape.luna.session.OpenAI", side_effect=apis))
        focus = self.enterContext(patch("gruve.service.ordered.focus", return_value="43"))
        self.luna()
        await self.call("engine", name="segments-soniox")
        self.ready("Earlier")
        await self.record("Earlier")
        await self.delivered()
        word = "A red kite. Luna fix red."
        await self.begin(word)
        take = self.controller.pending_takes[0]
        editor = take.editor
        await self.until(lambda: apis[1].writing.is_set())
        self.assertEqual(apis[1].writes[0]["context"], "Earlier")
        focus.return_value = "44"
        await self.call("toggle")
        self.assertEqual(editor.session.context, "")
        self.assertTrue(editor.session.task.cancelled())
        take.draft_update({"id":editor.ident, "segment":dict(type="segment", id=2, state="text", text=word)})
        self.assertNotIn(2, editor.parts)
        self.ready(word)
        await self.delivered()
        self.assertEqual(apis[2].writes[0]["context"], "")
        self.assertEqual(self.file.read_text(), "capture Earlier\ncapture A blue kite.\n")
        self.assertTrue(all(api.closed for api in apis))
        self.assertIsNone(self.controller.editors.previous)

    async def test_after_stop_never_feeds_script_additions_to_the_followup(self):
        from ..shape.luna.test_session import Model
        api = Model()
        self.enterContext(patch("gruve.shape.luna.session.OpenAI", return_value=api))
        self.enterContext(patch("gruve.service.ordered.focus", return_value="43"))
        self.luna({"type":"suffix", "text":" Private."})
        word = "A red kite. Luna fix red."
        await self.begin(word)
        self.assertFalse(api.reads)
        self.ready(word)
        await self.call("toggle")
        await self.delivered()
        self.assertEqual(self.file.read_text(), "capture A blue kite. Private.\n")
        self.assertIsNone(self.controller.editors.previous)

    async def test_reverse_completion_mixed_engines_captures_settings_and_hides_text(self):
        await self.record("a-long-private-phrase")
        self.assertTrue((await self.call("status"))["queue_start"])
        self.assertFalse((await self.call("engine", name="parakeet"))["queue_start"])
        await self.call("engine", name="soniox")
        self.home.select_input("changed")
        self.ready("short")
        await self.record("short")
        await self.until(lambda: any(r["status"] == "Waiting" for r in self.history.recent()))
        self.assertFalse(self.file.exists())
        state = await self.call("status")
        self.assertEqual([r["engine"] for r in state["queue"]], ["xai", "soniox"])
        self.assertNotIn("short", json.dumps(state))
        self.assertNotIn("clip", json.dumps(state))
        self.assertTrue(state["queue_start"])
        self.ready("a-long-private-phrase")
        await self.delivered()
        self.assertEqual(self.file.read_text(), "capture a-long-private-phrase\nchanged short\n")
        self.assertEqual([row["text"] for row in self.history.recent()], ["short", "a-long-private-phrase"])
        self.assertEqual(self.history.recent()[0]["clip"], {"ms": 100, "peaks": [3, 5]})
        self.assertFalse((await self.call("status"))["queue_start"])
        self.assertTrue(all(row["status"] == "Delivered" for row in self.history.recent()))

    async def test_filter_can_finish_while_recording_again(self):
        script(self.home.presets/"slow", f'''
import time, pathlib
root=pathlib.Path({str(self.root)!r})
text=sys.stdin.read()
(root/"filtering").touch()
while not (root/"release").exists(): time.sleep(.005)
sys.stdout.write(text.upper())''')
        self.home.select_preset("slow")
        self.ready("first", "second", "cleanup-first")
        await self.record("first")
        await self.until(lambda: (self.root/"filtering").exists())
        self.home.select_preset("none")
        await self.begin("second")
        self.ready("release")
        await self.until(lambda: self.file.exists() and self.file.read_text() == "capture FIRST\n")
        self.assertEqual((await self.call("status"))["state"], "recording")
        await self.call("toggle")
        await self.delivered()
        self.assertEqual(self.file.read_text(), "capture FIRST\ncapture second\n")
        (self.root/"cleanup-first").unlink()
        row = self.history.recent()[1]
        self.assertEqual((row["raw"], row["text"]), ("first", "FIRST"))

    async def test_failed_head_releases_successor_and_reports_the_failure(self):
        await self.record("failure")
        self.ready("ok")
        await self.record("ok")
        self.ready("failure")
        await self.delivered()
        self.assertEqual(self.file.read_text(), "capture ok\n")
        self.assertIn("recognition failed", (await self.call("status"))["error"])
        self.assertEqual(len(self.history.recent()), 1)
        await self.call("engine", name="soniox")
        self.assertIsNone((await self.call("status"))["error"])
        await self.call("shutdown", timeout=4)

    async def test_hold_a_slow_job_for_history_and_release_even_future_pastes(self):
        state = await self.begin("later")
        first = state["queue"][0]
        self.assertFalse(first["can_hold"])
        with self.assertRaisesRegex(RuntimeError, "stopped dictation"):
            await self.call("hold", id=first["id"])
        await self.call("stop")
        self.ready("ready", "new")
        await self.record("ready")
        await self.until(lambda: "waiting" in self.controller.state["pipeline"])
        with self.assertRaisesRegex(RuntimeError, "stopped dictation"):
            await self.call("hold", id=first["id"], started=0)
        state = await self.call("hold", id=first["id"], started=first["started"])
        self.assertTrue(state["queue"][0]["history_only"])
        await self.until(lambda: len(self.controller.pending_takes) == 1)
        self.assertEqual(self.file.read_text(), "capture ready\n")
        await self.record("new")
        await self.until(lambda: len(self.controller.pending_takes) == 1)
        self.ready("later")
        await self.delivered()
        self.assertEqual(self.file.read_text(), "capture ready\ncapture new\n")
        last = self.history.recent()[-1]
        self.assertEqual((last["text"], last["status"]), ("later", "Kept in history"))

    async def test_failed_start_and_full_queue_never_overtake_or_stop_a_recording(self):
        await self.record("first")
        (self.root/"next").write_text("bad")
        with self.assertRaisesRegex(RuntimeError, "start failed"):
            await self.call("start")
        with patch("gruve.service.ordered.MAX_PENDING", 1):
            with self.assertRaisesRegex(RuntimeError, "queue is full"):
                await self.call("toggle")
        self.assertEqual(len(self.controller.pending_takes), 1)
        self.ready("first")
        await self.delivered()
        self.assertEqual(self.file.read_text(), "capture first\n")

    async def test_held_result_can_arrive_after_a_full_history_of_newer_results(self):
        with patch("gruve.service.history.LIMIT", 2):
            await self.record("late")
            await self.call("hold", id=1)
            self.ready("x", "y", "z")
            for word in "xyz":
                await self.record(word)
                await self.until(lambda: len(self.controller.pending_takes) == 1)
            self.ready("late")
            await self.delivered()
            self.assertEqual([r["text"] for r in self.history.recent()], ["z", "late"])
            self.assertEqual(self.history.recent()[-1]["status"], "Kept in history")

    async def test_history_control_notifies_idle_subscribers_and_refuses_a_different_profile(self):
        async def subscribe():
            reader, writer = await asyncio.open_unix_connection(self.run_dir/"control.sock")
            self.addCleanup(writer.close)
            writer.write(b'{"command":"subscribe"}\n')
            await writer.drain()
            return reader

        async def initial(reader):
            return json.loads(await asyncio.wait_for(reader.readline(), 2))["history_enabled"]

        original = await subscribe()
        self.assertTrue(await initial(original))
        self.assertFalse(await asyncio.to_thread(self.history.configure, self.home, self.run_dir, False))
        self.assertFalse(await initial(original))
        self.assertFalse(await initial(await subscribe()))
        different = History(self.root/"other"/"state.json")
        with self.assertRaisesRegex(RuntimeError, "different history"):
            await asyncio.to_thread(different.configure, self.home, self.run_dir, True)
        with self.assertRaisesRegex(RuntimeError, "different history"):
            await asyncio.to_thread(different.configure, self.home, self.run_dir)
        self.assertFalse(await asyncio.to_thread(self.history.configure, self.home, self.run_dir))
        self.assertFalse(self.history.enabled())
        self.history.set_enabled(self.home, True)  # Outside change before a new subscription.
        self.assertTrue(await initial(await subscribe()))
        self.assertTrue(await asyncio.to_thread(self.history.configure, self.home, self.run_dir, True))
        self.assertTrue(await initial(original))

    async def test_public_history_commands_use_the_running_service_and_do_not_print_words(self):
        async def command(*args):
            process = await asyncio.create_subprocess_exec(
                sys.executable, "-m", "gruve.service", "--runtime", str(self.run_dir),
                "--config", str(self.home.root/"config.toml"), "--state", str(self.state), "history", *args,
                stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.PIPE)
            out, err = await asyncio.wait_for(process.communicate(), 4)
            self.assertEqual(process.returncode, 0, err)
            return out.decode()
        self.assertIn("History off", await command("off"))
        self.assertIn("History off", await command("status"))
        self.assertFalse((await self.call("status"))["history_enabled"])
        ident = self.controller.recovery.add(1, "xai", None, "redacted words", "polished words")
        listing = await command("unsent")
        self.assertNotIn("words", listing)
        self.assertEqual(json.loads(listing)[0]["id"], ident)
        self.assertEqual(await command("discard-unsent", ident), "")
        self.assertFalse(json.loads(await command("unsent")))
        self.assertIn("Saving", await command("on"))

    async def test_privacy_is_independent_of_old_results_and_audio(self):
        self.ready("first", "private", "third")
        await self.record("first")
        await self.delivered()
        files = [self.history.path, self.root/"last-transcript.txt"]
        before = [p.read_bytes() for p in files]
        self.history.set_enabled(self.home, False)
        self.assertFalse((await self.call("status"))["history_enabled"])
        self.assertFalse(History(self.state).enabled())
        await self.begin("private")
        with self.assertRaisesRegex(ValueError, "Finish pending"):
            self.history.set_enabled(self.home, True)
        await self.call("toggle")
        await self.delivered()
        self.assertEqual([p.read_bytes() for p in files], before)
        self.assertFalse((await self.call("status"))["unsent"])
        self.history.set_enabled(self.home, True)
        await self.record("third")
        await self.delivered()
        self.assertEqual([i["text"] for i in self.history.recent()], ["third", "first"])
        self.assertEqual(self.file.read_text().splitlines(), ["capture first", "capture private", "capture third"])

    async def test_incomplete_speech_with_saving_off_is_recoverable_but_never_pasted(self):
        self.history.set_enabled(self.home, False)
        self.ready("partial-result", "later")
        await self.record("partial-result")
        await self.record("later")
        await self.delivered()
        self.assertEqual(self.file.read_text(), "capture later\n")
        state = await self.call("status")
        self.assertNotIn("partial-result", str(state))
        item, = state["unsent"]
        self.assertTrue(item["incomplete"])
        self.assertEqual((await self.call("unsent-text", id=item["id"]))["text"], "partial-result")
        self.assertFalse(self.history.path.exists() or (self.root/"last-transcript.txt").exists())

    async def test_unsent_in_memory_is_limited_explicit_and_never_in_status(self):
        self.history.set_enabled(self.home, False)
        script(self.home.presets/"process", "print('done', sys.stdin.read(), end='')")
        self.home.select_preset("process")
        for word in ("one-phrase", "two-phrase", "three-phrase", "four-phrase"):
            with patch("gruve.service.ordered.focus", side_effect=["42", "42", "99"]):
                await self.record(word)
                row = self.controller.state["queue"][0]
                self.assertFalse(row["can_hold"])
                with self.assertRaisesRegex(RuntimeError, "Choose a stopped"):
                    await self.call("hold", id=row["id"])
                self.ready(word)
                await self.delivered()
            state = await self.call("status")
            self.assertNotIn(word, str(state))
            if word == "one-phrase":
                expired = state["unsent"][0]["id"]
        self.assertEqual(len(state["unsent"]), 3)
        with self.assertRaisesRegex(RuntimeError, "no longer in memory"):
            await self.call("unsent-text", id=expired)
        ident = state["unsent"][0]["id"]
        self.assertEqual((await self.call("unsent-text", id=ident))["text"], "done four-phrase")
        self.assertEqual((await self.call("unsent-text", id=ident, raw=True))["text"], "four-phrase")
        self.assertTrue((await self.call("discard-unsent", id=ident))["discarded"])
        with self.assertRaisesRegex(RuntimeError, "no longer in memory"):
            await self.call("unsent-text", id=ident)
        self.assertFalse(self.file.exists() or self.history.path.exists() or (self.root/"last-transcript.txt").exists())

    async def test_insert_requires_a_waiting_take_and_a_focused_menu_and_skips_paste(self):
        with (register(self.run_dir, 88), patch("gruve.service.ordered.focus", return_value="42") as active,
              patch("gruve.service.ordered.run", return_value="0")):
            self.ready("words")
            take = (await self.begin("words"))["recording_plan"]
            ident = dict(id=take["id"], started=take["started"])
            with self.assertRaisesRegex(RuntimeError, "Focus Studio"):
                await self.call("insert-here", **ident)
            active.return_value = "88"
            with self.assertRaisesRegex(RuntimeError, "no longer waiting"):
                await self.call("insert-here", **ident)
            await self.call("toggle")
            await self.until(lambda: self.controller.state["queue"][0]["can_insert"])
            with self.assertRaisesRegex(RuntimeError, "no longer waiting"):
                await self.call("insert-here", id=take["id"], started=0)
            self.assertEqual(await self.call("insert-here", **ident), {"text": "words"})
            with self.assertRaisesRegex(RuntimeError, "no longer waiting"):
                await self.call("insert-here", **ident)
            active.return_value = "42"
            await self.delivered()
        self.assertFalse(self.file.exists())
        self.assertEqual(self.history.recent()[0]["status"], "Sent to Studio")

    async def test_lost_insert_reply_remains_recoverable_and_does_not_consume_a_second_result(self):
        self.history.set_enabled(self.home, False)
        self.ready("two-results")
        with patch("gruve.service.ordered.focus", return_value="42") as active:
            row = (await self.begin("two-results"))["recording_plan"]
            active.return_value = "88"
            with register(self.run_dir, 88):
                await self.call("toggle")
                await self.until(lambda: self.controller.state["queue"][0]["can_insert"])
                _, writer = await asyncio.open_unix_connection(self.run_dir/"control.sock")
                message = dict(command="insert-here", id=row["id"], started=row["started"])
                writer.write((json.dumps(message) + "\n").encode())
                await writer.drain()
                writer.close()
                await writer.wait_closed()
                await self.until(lambda: self.controller.state["unsent"])
                active.return_value = "42"
                await self.delivered()
        later, first = (await self.call("status"))["unsent"]
        self.assertTrue(first["awaiting_insert"])
        self.assertFalse(later["awaiting_insert"])
        self.assertEqual((await self.call("unsent-text", id=first["id"]))["text"], "two-results")
        self.assertEqual((await self.call("unsent-text", id=later["id"]))["text"], "other-words")
        self.assertFalse(self.history.path.exists() or self.file.exists())

    async def test_successful_insert_with_saving_off_acknowledges_one_specific_result(self):
        self.history.set_enabled(self.home, False)
        self.ready("words")
        script(self.home.presets/"fail", "sys.exit(9)")
        self.home.select_preset("fail")
        with patch("gruve.service.ordered.focus", return_value="42") as active:
            row = (await self.begin("words"))["recording_plan"]
            active.return_value = "88"
            with register(self.run_dir, 88):
                await self.call("toggle")
                await self.until(lambda: self.controller.state["queue"][0]["can_insert"])
                reply = await self.call("insert-here", id=row["id"], started=row["started"])
                self.assertEqual(reply["text"], "words")
                self.assertTrue(reply["raw_fallback"])
                await self.call("discard-unsent", id=reply["receipt"])
                await self.delivered()
        self.assertFalse((await self.call("status"))["unsent"])
        self.assertFalse(self.history.path.exists() or self.file.exists())

    async def test_script_errors_cannot_echo_text_to_status(self):
        script(self.home.presets/"fail", "sys.stderr.write(sys.stdin.read()); sys.exit(9)")
        self.home.select_preset("fail")
        self.ready("secret-phrase")
        await self.record("secret-phrase")
        await self.delivered()
        status = await self.call("status")
        self.assertNotIn("secret-phrase", str(status))
        self.assertIn("exited 9", str(status))
        self.assertEqual(self.file.read_text(), "capture secret-phrase\n")

    async def test_stop_in_controls_waits_for_original_target(self):
        with register(self.run_dir, 88), patch("gruve.service.ordered.focus", return_value="42") as active, \
                patch("gruve.service.ordered.run", return_value="0"):
            self.ready("mine")
            await self.begin("mine")
            active.return_value = "88"   # Raise the already running menu over this editor.
            await self.call("toggle")
            await self.until(lambda: "original window" in self.controller.state["queue"][0]["pipeline"])
            self.assertFalse(self.file.exists())
            self.assertTrue(self.controller.state["queue"][0]["can_hold"])
            active.return_value = "42"
            await self.delivered()
        self.assertEqual(self.file.read_text(), "capture mine\n")
        self.assertIsNone(current(self.run_dir))

    async def test_hold_in_controls_releases_delivery_without_pasting(self):
        with patch("gruve.service.ordered.focus", return_value="42"):
            await self.begin("mine")
        with register(self.run_dir, 88), patch("gruve.service.ordered.focus", return_value="88"):
            self.ready("mine")
            await self.call("toggle")
            await self.until(lambda: "original window" in self.controller.state["queue"][0]["pipeline"])
            entry = self.controller.state["queue"][0]
            await self.call("hold", id=entry["id"], started=entry["started"])
            await self.delivered()
        self.assertFalse(self.file.exists())
        self.assertEqual(self.history.recent()[0]["status"], "Kept in history")

    async def test_controls_timeout_never_changes_the_destination(self):
        self.ready("mine")
        with register(self.run_dir, 88), patch("gruve.service.ordered.focus", side_effect=["42", "88", "88"]), \
                patch("gruve.service.ordered.run", return_value="0"), patch("gruve.service.ordered.MENU_WAIT", 0):
            with register(self.run_dir, 89) as previous:
                self.assertEqual(previous[1], "88")
            await self.record("mine")
            await self.delivered()
        self.assertFalse(self.file.exists())
        self.assertEqual(self.history.recent()[0]["status"], "Not delivered")
        self.assertEqual(self.history.recent()[0]["delivery_issue"], "focus")

    async def test_start_and_stop_inside_controls_has_no_implicit_destination(self):
        self.ready("mine")
        with register(self.run_dir, 88), patch("gruve.service.ordered.focus", return_value="88"):
            await self.record("mine")
            await self.delivered()
        self.assertFalse(self.file.exists())
        self.assertEqual(self.history.recent()[0]["text"], "mine")

    async def test_unknown_window_cannot_redirect_to_an_earlier_editor(self):
        self.ready("mine")
        with patch("gruve.service.ordered.focus", return_value="42") as active:
            await self.begin("mine")
            with register(self.run_dir, 88), patch("gruve.service.ordered.run", side_effect=RuntimeError):
                active.return_value = "77"
                await self.call("toggle")
                active.return_value = "42"
                await self.delivered()
        self.assertFalse(self.file.exists())

    async def test_changed_target_keeps_the_text_and_never_executes_input(self):
        self.ready("mine")
        with patch("gruve.service.ordered.focus", side_effect=["42", "42", "99"]):
            await self.record("mine")
            await self.delivered()
        self.assertFalse(self.file.exists())
        row, = self.history.recent()
        self.assertEqual(row["status"], "Not delivered")
        self.assertEqual(row["text"], "mine")
        self.assertEqual(row["delivery_issue"], "focus")

    async def test_can_select_the_target_while_speaking(self):
        self.ready("mine")
        with patch("gruve.service.ordered.focus", side_effect=["42", "99", "99"]):
            await self.record("mine")
            await self.delivered()
        self.assertEqual(self.file.read_text(), "capture mine\n")

    async def test_cancelled_listener_does_not_keep_words_in_memory(self):
        from .test_controller import LISTENER_ENGINE
        self.controller.config["engines"]["parakeet"] = dict(
            protocol="process", connect_timeout=3,
            argv=[sys.executable, "-c", LISTENER_ENGINE, "{socket}", str(self.root)])
        await self.call("engine", name="parakeet-classic")
        self.history.set_enabled(self.home, False)
        script(self.home.presets/"pause", f"""
import pathlib, time
pathlib.Path({str(self.root/'filtering')!r}).touch()
time.sleep(15)
""")
        self.home.select_preset("pause")
        with patch("gruve.service.ordered.focus", return_value="42"):
            await self.call("start")
            await self.until(lambda: (self.root/"filtering").exists())
            await self.call("cancel")
            await self.until(lambda: not self.controller.delivering)
        self.assertFalse((await self.call("status"))["unsent"])
        self.assertFalse(self.file.exists() or self.history.path.exists() or (self.root/"last-transcript.txt").exists())

    async def test_rejected_listener_start_cannot_retarget_the_last_phrase(self):
        from .test_controller import LISTENER_ENGINE
        self.controller.config["engines"]["parakeet"] = dict(
            protocol="process", connect_timeout=3,
            argv=[sys.executable, "-c", LISTENER_ENGINE, "{socket}", str(self.root)])
        await self.call("engine", name="parakeet-classic")
        script(self.home.presets/"slow", f'''
import time, pathlib
root = pathlib.Path({str(self.root)!r})
(root/"filtering").touch()
while not (root/"release").exists(): time.sleep(.005)
sys.stdout.write(sys.stdin.read())''')
        self.home.select_preset("slow")
        with patch("gruve.service.ordered.focus", return_value="42") as active:
            await self.call("start")
            await self.until(lambda: (self.root/"filtering").exists())
            await self.call("stop")
            active.return_value = "99"
            self.controller.destination.unconfirmed.add("42")
            with self.assertRaisesRegex(RuntimeError, "busy"):
                await self.call("start")
            self.assertEqual(self.controller.destination.unconfirmed, {"42"})
            self.ready("release")
            await asyncio.wait_for(self.controller.completion_task, 4)
        self.assertFalse(self.file.exists())
        self.assertEqual([r["status"] for r in self.history.recent()], ["Not delivered"] * 2)

    async def test_failure_at_stop_still_drains_pending_recognition(self):
        await self.record("earlier")
        await self.begin("stop-error")
        closing = asyncio.create_task(self.call("shutdown", timeout=4))
        await self.until(lambda: self.controller.stop_error)
        self.assertFalse(closing.done())
        self.ready("earlier")
        with self.assertRaisesRegex(RuntimeError, "WAV finalization failed"):
            await closing
        await asyncio.wait_for(self.serving, 4)
        self.assertEqual(self.file.read_text(), "capture earlier\n")

    async def test_classic_listener_can_change_windows_between_phrases(self):
        from .test_controller import LISTENER_ENGINE
        self.controller.config["engines"]["parakeet"] = dict(
            protocol="process", connect_timeout=3,
            argv=[sys.executable, "-c", LISTENER_ENGINE, "{socket}", str(self.root)])
        await self.call("engine", name="parakeet-classic")
        with patch("gruve.service.ordered.focus", return_value="42") as active:
            await self.call("start")
            await self.until(lambda: self.controller.received_segments == 1)
            await self.controller.queue.join()
            active.return_value = "99"
            await self.call("stop")
            await asyncio.wait_for(self.controller.completion_task, 4)
        self.assertEqual(self.file.read_text(), "capture one\ncapture two\n")

    async def test_shutdown_waits_for_cleanup_after_the_engine_replies(self):
        self.ready("one", "check-retirement")
        await self.record("one")
        await self.delivered()
        await self.call("shutdown", timeout=4)
        self.assertTrue((self.root/"retired").exists())

    async def test_action_waits_for_previous_take_and_has_no_history_row(self):
        script(self.home.presets/"last.action", f'open({str(self.file)!r}, "a").write("action " + sys.stdin.read())')
        await self.record("ordinary")
        self.home.select_preset("last.action")
        self.ready("command")
        await self.record("command")
        await self.until(lambda: "waiting" in self.controller.state["pipeline"])
        with self.assertRaisesRegex(RuntimeError, "stopped dictation"):
            await self.call("hold", id=2)
        self.assertFalse(self.file.exists())
        self.ready("ordinary")
        await self.delivered()
        self.assertEqual(self.file.read_text(), "capture ordinary\naction command")
        self.assertEqual([r["text"] for r in self.history.recent()], ["ordinary"])

    async def test_shutdown_drains_earlier_result_and_blocks_cut_off_action(self):
        await self.record("ordinary")
        script(self.home.presets/"last.action", f'open({str(self.file)!r}, "a").write("bad")')
        self.home.select_preset("last.action")
        await self.begin("command")
        self.ready("ordinary", "command")
        with self.assertRaisesRegex(RuntimeError, "shutdown ended"):
            await self.call("shutdown", timeout=4)
        await asyncio.wait_for(self.serving, 4)
        self.assertEqual(self.file.read_text(), "capture ordinary\n")

    async def test_shutdown_timeout_cancels_waiting_delivery_and_reaps_engines(self):
        await self.record("stuck")
        self.ready("saved")
        await self.record("saved")
        await self.until(lambda: any(r["status"] == "Waiting" for r in self.history.recent()))
        with self.assertRaisesRegex(RuntimeError, "drain timed out"):
            await self.call("shutdown", timeout=.1)
        await asyncio.wait_for(self.serving, 4)
        self.assertFalse(self.file.exists())
        self.assertEqual(self.history.recent()[0]["text"], "saved")

    async def test_warm_reselection_clears_a_drained_failure(self):
        name = "local/whisper-small"
        await self.call("engine", name=name)
        self.controller.failure = self.controller.problem = "old failure"
        selection = self.controller.selection
        await self.call("engine", name=name)
        self.assertEqual(self.controller.selection, selection)
        self.assertIsNone(self.controller.problem)
        self.assertIsNone(self.controller.failure)
        await self.call("shutdown", timeout=4)

    async def test_stop_rechecks_engine_cleanup_after_focus_lookup(self):
        await self.begin("one")
        take = self.controller.pending_takes[0]
        async def failing():
            take._cleanup_active = True
            return "new-window"
        try:
            with patch("gruve.service.ordered.focus", failing), patch.object(take, "stop") as stop:
                await self.call("stop")
                stop.assert_not_called()
        finally:
            take._cleanup_active = False
            self.ready("one")
        await self.call("stop")
        await self.delivered()

    async def test_opt_in_standby_preserves_one_mic_and_resets_on_selection(self):
        self.ready("allows-standby")
        await self.begin("one")
        first = self.controller.pending_takes[0]
        await self.until(lambda: self.controller.standby)
        standby = self.controller.standby
        self.assertIsNot(first, standby)
        self.assertFalse(standby.capture_active)
        self.assertEqual(self.controller.pending_takes, [first])
        await self.call("stop")
        await self.begin("two")
        self.assertIs(self.controller.pending_takes[-1], standby)
        await self.call("stop")
        await self.until(lambda: self.controller.standby)
        self.ready("one", "two")
        await self.delivered()
        self.assertEqual(self.file.read_text(), "capture one\ncapture two\n")
        await self.call("engine", name="soniox")
        await self.until(lambda: not self.controller.engines)
        self.assertIsNone(self.controller.standby)

    async def test_warm_local_reuse_keeps_the_announcement_count(self):
        await self.call("engine", name="local/whisper-base")
        self.ready("short", "again")
        await self.record("short")
        await self.delivered()
        cached = self.controller.standby
        self.assertIsNotNone(cached)
        await self.record("again")
        await self.delivered()
        self.assertIs(self.controller.standby, cached)
        self.assertEqual(self.file.read_text(), "capture short\ncapture again\n")
        await self.call("shutdown", timeout=4)

    async def test_cleanup_does_not_hold_up_next_capture_or_delivery(self):
        self.ready("one", "two", "cleanup-one")
        await self.record("one")
        await self.delivered()
        self.assertTrue(self.controller.monitors)
        async with asyncio.timeout(3):
            await self.record("two")
            await self.delivered()
        self.assertEqual(self.file.read_text(), "capture one\ncapture two\n")
        (self.root/"cleanup-one").unlink()
        await self.call("shutdown", timeout=4)

    async def test_duplicate_start_is_idempotent_and_stop_does_not_start_again(self):
        await self.begin("one")
        first = self.controller.pending_takes[0]
        await self.call("start")
        self.assertEqual(self.controller.pending_takes, [first])
        await self.call("stop")
        await self.call("stop")
        self.assertFalse(self.controller.capture_active)
        self.assertEqual(self.controller.pending_takes, [first])
        self.ready("one")
        await self.delivered()
        self.assertEqual(self.file.read_text(), "capture one\n")
