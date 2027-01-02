"""The launcher may restore only the service it paused, even on cleanup errors."""

from pathlib import Path
import runpy
import subprocess
import tempfile
import unittest
from unittest.mock import Mock, patch


class Trial(unittest.TestCase):
    def setUp(self):
        path = Path(__file__).resolve().parents[1] / "tools/number-one-codex"
        self.ns = runpy.run_path(str(path))["run_trial"].__globals__
        self.ns.update(tell=Mock(), active=Mock(return_value=False),
                       regular_matches=Mock(return_value=True), regular_unit=Mock())

    def test_a_late_exit_can_still_restore_the_regular_build(self):
        self.ns["regular_unit"].side_effect = [(71, True), (0, False)]
        with patch("time.sleep"), patch("subprocess.run") as run:
            run.return_value.returncode = 0
            self.ns["restore_regular"](71)
        self.assertEqual(run.call_count, 2)
        self.assertEqual(run.call_args_list[0].args[0][0], "systemd-run")
        self.assertEqual(run.call_args_list[1].args[0][-1], "status")

    def test_never_compete_with_a_replacement_or_an_unfinished_shutdown(self):
        with patch("time.sleep"), patch("subprocess.run") as run:
            self.ns["regular_unit"].return_value = (72, True)
            self.ns["restore_regular"](71)
            self.ns["regular_unit"].return_value = (71, True)
            with self.assertRaisesRegex(RuntimeError, "not exited"):
                self.ns["restore_regular"](71)
            self.ns["regular_unit"].return_value = (0, False)
            self.ns["active"].return_value = True
            self.ns["restore_regular"](71)
            run.assert_not_called()

    def test_terminate_then_kill_a_stuck_trial_child_and_wait_for_exit(self):
        child = Mock()
        child.poll.return_value = None
        child.wait.side_effect = [subprocess.TimeoutExpired("trial", 20), -9]
        self.ns["finish_child"](child, 20)
        child.terminate.assert_called_once()
        child.kill.assert_called_once()
        self.assertEqual(child.wait.call_count, 2)

    def test_a_panel_that_lost_its_desktop_is_started_again(self):
        gone, back = Mock(), Mock()
        gone.poll.return_value = 1
        back.poll.return_value = None
        panels = Mock(side_effect=[[Mock(), gone], [Mock(), back]])
        self.ns.update(panel=panels, finish_child=Mock(), wait_for_audio=Mock(return_value="ready"))
        self.ns["active"].side_effect = [False, True]
        with tempfile.TemporaryDirectory() as tmp, \
                patch.dict("os.environ", XDG_RUNTIME_DIR=tmp, DISPLAY=":999"), \
                patch("os.access", return_value=True), patch("shutil.which", return_value="npi"), \
                patch("signal.signal"), patch("subprocess.Popen") as launch:
            service = launch.return_value
            service.poll.return_value = None
            waiting = subprocess.TimeoutExpired("trial", .5)
            service.wait.side_effect = [waiting, waiting, 0]
            self.assertEqual(self.ns["run_trial"](False), 0)
        self.assertEqual(panels.call_count, 2)
        self.assertIn(back, [call.args[0] for call in self.ns["finish_child"].call_args_list])

    def test_cleanup_error_cannot_skip_recovery(self):
        restored = Mock()

        def pause(runtime, recovery):
            recovery.callback(restored)

        self.ns.update(pause_regular=pause, finish_child=Mock(side_effect=OSError("cleanup")),
                       panel=Mock(return_value=[Mock(), Mock()]),
                       wait_for_audio=Mock(side_effect=RuntimeError("microphone")))
        self.ns["active"].side_effect = [False, True]
        with tempfile.TemporaryDirectory() as tmp, \
                patch.dict("os.environ", XDG_RUNTIME_DIR=tmp, DISPLAY=":999"), \
                patch("os.access", return_value=True), patch("shutil.which", return_value="npi"), \
                patch("signal.signal"), patch("subprocess.Popen") as launch:
            launch.return_value.poll.return_value = None
            with self.assertRaisesRegex(OSError, "cleanup"):
                self.ns["run_trial"](True)
        restored.assert_called_once()
        self.assertEqual(self.ns["finish_child"].call_count, 3)
