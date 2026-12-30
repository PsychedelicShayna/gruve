"""Unit checks for X11 delivery. No display, clipboard or input executable."""
import asyncio
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import AsyncMock, Mock, patch

from . import guarded
from .input_methods import BUILTIN_INPUTS


class DestinationTest(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.method = Path(folder.name) / "ctrl-shift-v"
        self.method.write_text(BUILTIN_INPUTS[self.method.name])
        self.destination = guarded.Destination()

    async def test_pin_requires_exact_x11_window(self):
        token = "v1/12/34/56/34/78/unix/:999"
        with patch.dict(os.environ, DISPLAY=":999", WAYLAND_DISPLAY=""), \
             patch.object(guarded, "paste_helper", return_value="helper"), \
             patch.object(guarded, "run", side_effect=[token + "\n", "", token, OSError()]) as run:
            self.assertEqual(await guarded.pin_voice_target("12"), token)
            run.assert_awaited_once_with(["helper", "--pin", "12"], "", timeout=2, private=True)
            for target in ("12", "99", "12", "0", "", None, "012", "--voice", "4294967296"):
                with self.assertRaises(RuntimeError):
                    await guarded.pin_voice_target(target)
            os.environ["WAYLAND_DISPLAY"] = "wayland-1"
            with self.assertRaises(RuntimeError):
                await guarded.pin_voice_target("12")
            self.assertEqual(run.await_count, 4)

    async def test_voice_refuses_custom_type_empty_text_and_unverified_targets(self):
        token = "v1/12/34/56/34/78/unix/:999"
        typed = self.method.with_name("type")
        typed.write_text(BUILTIN_INPUTS["type"])
        with patch.dict(os.environ, DISPLAY=":999", WAYLAND_DISPLAY=""), \
             patch.object(guarded, "run") as run, \
             patch.object(guarded.asyncio, "create_subprocess_exec") as spawn:
            for method, text, pin in [(typed, "text", token), (self.method, "   ", token),
                                      (self.method, "text", ""), (self.method, "text", "v1/9/1")]:
                with self.assertRaises(RuntimeError):
                    await self.destination.send_voice(method, text, "12", pin, submit=True)
            self.method.write_text("# custom\n")
            with self.assertRaises(RuntimeError):
                await self.destination.send_voice(self.method, "text", "12", token, submit=False)
            run.assert_not_called()
            spawn.assert_not_called()

    async def test_voice_receipt_belongs_to_requested_operation_and_never_retries(self):
        token = "v1/12/34/56/34/78/unix/:999"
        proc = Mock(returncode=0)
        proc.stdin.drain = AsyncMock()
        proc.stdout.readline = AsyncMock(side_effect=[b"pasted\n", b"submitted\n", b"withheld\n", b"received\n"])
        with patch.dict(os.environ, DISPLAY=":999", WAYLAND_DISPLAY=""), \
             patch.object(guarded, "paste_helper", return_value="helper"), \
             patch.object(guarded, "remember", side_effect=lambda p: p), \
             patch.object(guarded.asyncio, "create_subprocess_exec", return_value=proc) as spawn:
            for submit, wanted in [(False, True), (True, True), (True, False)]:
                result = await self.destination.send_voice(self.method, "message\n", "12", token, submit=submit)
                self.assertIs(result, wanted)
                self.assertEqual(spawn.await_args.args, ("helper", "--submit" if submit else "--voice",
                                                       "12", "ctrl-shift-v", token))
                proc.stdin.write.assert_called_with(b"message ")
                self.assertIs(self.destination.owner, proc)
            with self.assertRaisesRegex(RuntimeError, "unconfirmed"):
                await self.destination.send_voice(self.method, "message", "12", token, submit=True)
            with self.assertRaisesRegex(RuntimeError, "earlier paste"):
                await self.destination.send_voice(self.method, "message", "12", token, submit=True)
            self.assertEqual(spawn.await_count, 4)

    async def test_cancel_ends_voice_helper_before_releasing_queue(self):
        token = "v1/12/34/56/34/78/unix/:999"
        proc = Mock(returncode=None)
        proc.stdin.drain = AsyncMock()
        proc.stdout.readline = AsyncMock(side_effect=asyncio.CancelledError)
        proc.wait = AsyncMock()
        with patch.dict(os.environ, DISPLAY=":999", WAYLAND_DISPLAY=""), \
             patch.object(guarded, "paste_helper", return_value="helper"), \
             patch.object(guarded, "remember", side_effect=lambda p: p), \
             patch.object(guarded.asyncio, "create_subprocess_exec", return_value=proc):
            with self.assertRaises(asyncio.CancelledError):
                await self.destination.send_voice(self.method, "message", "12", token, submit=True)
            proc.started.send_group.assert_called_once()
            proc.wait.assert_awaited_once()
            self.assertIn("12", self.destination.unconfirmed)

    async def test_review_frames_utf8_and_holds_only_the_private_control_pipe(self):
        token = "v1/12/34/56/34/78/unix/:999"
        proc = Mock(returncode=None)
        proc.stdin.drain = AsyncMock()
        proc.stdout.readline = AsyncMock(return_value=b"review\n")
        with patch.dict(os.environ, DISPLAY=":999", WAYLAND_DISPLAY=""), \
             patch.object(guarded, "paste_helper", return_value="helper"), \
             patch.object(guarded, "remember", side_effect=lambda p:p), \
             patch.object(guarded.asyncio, "create_subprocess_exec", return_value=proc) as spawn:
            result = await self.destination.send_voice(self.method,"☾", "12",token,submit=False,review=True)
            self.assertTrue(result)
            self.assertEqual(spawn.await_args.args,("helper","--review","12","ctrl-shift-v",token,"4"))
            proc.stdin.write.assert_called_once_with("☾ ".encode())
            proc.stdin.close.assert_not_called()
            with self.assertRaisesRegex(RuntimeError,"Invalid"):
                await self.destination.send_voice(self.method,"anything","12",token,submit=True,review=True)

    async def test_user_changes_take_precedence_even_at_a_builtin_path(self):
        self.method.write_text(BUILTIN_INPUTS[self.method.name].replace("GRUVE", "bnuuy-stt"))
        self.assertTrue(guarded.builtin(self.method))
        with self.method.open("a") as handle:
            handle.write("# personal\n")
        with patch.object(guarded, "run") as run:
            await self.destination.send(self.method, "one\n", "123")
        run.assert_awaited_once_with([str(self.method)], "one\n", guarded.INPUT_TIMEOUT, cwd=self.method.parent, private=True)

    async def test_type_never_follows_a_focus_change(self):
        method = self.method.with_name("type")
        method.write_text(BUILTIN_INPUTS["type"])
        with patch.object(guarded, "run") as run, patch.object(guarded, "focus", side_effect=["22", "10"]):
            with self.assertRaisesRegex(RuntimeError, "active window changed"):
                await self.destination.send(method, "x"*32, "22")
        run.assert_awaited_once()
        argv, text = run.await_args.args
        self.assertEqual(argv[argv.index("--window")+1], "22")
        self.assertEqual(text, "x"*24)

    async def test_only_positive_receipt_releases_the_destination(self):
        proc = Mock(returncode=0)
        proc.stdin.drain = AsyncMock()
        proc.stdout.readline = AsyncMock(side_effect=[b"unknown\n", b"received\n"])
        with patch.object(guarded, "installed", return_value=self.method), \
             patch.object(guarded.Path, "is_file", return_value=True), \
             patch.object(guarded, "refuse_in_test"), \
             patch.object(guarded, "remember", side_effect=lambda p: p), \
             patch.object(guarded.asyncio, "create_subprocess_exec", return_value=proc) as spawn:
            with self.assertRaisesRegex(RuntimeError, "unconfirmed"):
                await self.destination.send(self.method, "a\n\n", "12")
            proc.stdin.write.assert_called_once_with(b"a ")
            with self.assertRaisesRegex(RuntimeError, "earlier paste"):
                await self.destination.send(self.method, "b", "12")
            spawn.assert_awaited_once()
            await self.destination.send(self.method, "c", "13")
            self.assertIs(self.destination.owner, proc)
            self.assertEqual(spawn.await_count, 2)
            self.assertEqual(spawn.await_args.args[1:], ("13", "ctrl-shift-v"))
