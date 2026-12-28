import concurrent.futures
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from .history import History, LIMIT, Recovery


class HistoryTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.history = History(Path(tmp.name) / "state" / "selection.json")

    def test_delayed_result_retains_recording_order_and_exact_versions(self):
        h = self.history
        self.assertEqual(h.recent(), [])
        clip = {"ms": 1400, "peaks": [5, 25, 61]}
        second = h.start(20, "soniox", "terra", "two", clip)
        first = h.start(10, "openai", None, "Wrong\n☽")
        h.update(first, "Waiting", "Right\n☽\n")
        h.update(first, "Delivered")
        self.assertEqual([r["id"] for r in h.recent()], [second, first])
        self.assertEqual(h.recent()[0]["clip"], clip)
        self.assertNotIn("clip", h.recent()[1])
        self.assertEqual(h.path.stat().st_mode & 0o777, 0o600)
        with patch("gruve.deliver.desktop.copy_clipboard") as copy:
            h.copy(first)
            copy.assert_called_once_with("Right\n☽\n")
            h.copy(first, raw=True)
            copy.assert_called_with("Wrong\n☽")
            h.clear()
            h.update(second, "Delivered", "Coming back")
            self.assertEqual(h.recent(), [])
            with self.assertRaisesRegex(ValueError, "no longer"):
                h.copy(first)
            self.assertEqual(copy.call_count, 2)

    def test_concurrent_writers_and_retention(self):
        h = self.history
        with concurrent.futures.ThreadPoolExecutor(4) as group:
            list(group.map(lambda i: h.start(i, "xai", None, str(i)), range(LIMIT+3)))
        starts = [r["started"] for r in h.recent()]
        self.assertEqual(len(set(starts)), LIMIT)
        self.assertEqual(starts, sorted(starts, reverse=True))
        late = h.start(-1, "xai", None, "late result")
        self.assertTrue(h.update(late, "Kept in history"))
        self.assertEqual(h.recent()[-1]["id"], late)
        self.assertEqual(len(h.recent()), LIMIT)
        h.clear()
        self.assertFalse(h.update(late, "Delivered"))
        self.assertEqual(h.recent(), [])

    def test_offline_retention_persists_and_a_legacy_service_cannot_ignore_it(self):
        from .pipeline import Home
        home = Home(self.history.path.parent / "profile")
        runtime = home.root / "offline"
        self.assertFalse(self.history.configure(home, runtime, False))
        self.assertFalse(self.history.enabled())
        with patch("gruve.core.control.request", return_value={"state": "idle"}):
            with self.assertRaisesRegex(ValueError, "Restart"):
                self.history.configure(home, runtime, True)
        self.assertFalse(self.history.enabled())
        self.assertTrue(self.history.configure(home, runtime, True))

    def test_successful_insert_does_not_displace_real_failures(self):
        memory = Recovery()
        prior = [memory.add(i, "xai", None, "raw", "final") for i in range(3)]
        receipt = memory.add(4, "xai", None, "more", "clean", claimed=True)
        memory.request(dict(command="discard-unsent", id=receipt))
        self.assertEqual([r["id"] for r in memory.descriptions()], prior[::-1])
        for i in range(8):
            memory.add(i, "xai", None, "claimed", "text", claimed=True)
        rows = memory.descriptions()
        self.assertEqual(len(rows), 6)
        self.assertEqual([r["id"] for r in rows if not r["awaiting_insert"]], prior[::-1])

    def test_broken_file_is_never_silently_overwritten(self):
        h = self.history
        h.path.parent.mkdir()
        h.path.write_text("malformed")
        with self.assertRaises(ValueError):
            h.start(50, "xai", None, "speech")
        self.assertEqual(h.path.read_text(), "malformed")
        h.clear()
        self.assertEqual(h.recent(), [])
