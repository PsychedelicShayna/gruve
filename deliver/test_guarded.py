"""Unit checks for X11 delivery. No display, clipboard or input executable."""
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
